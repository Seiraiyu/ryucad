//! Duplicate work in a merge (#1362, design 1380): copper both sides
//! added for the same job. Two chains of tracks, one from each side,
//! between the same two pads or vias, or vias of one net crowded
//! together with one from each side. Legal, so DRC is silent; only both
//! sides adding it in one merge says it was duplicated, so the finding
//! is the merge's, a `board_redundant` warning with repairs that drop a
//! side's files.

use std::collections::{BTreeMap, BTreeSet};

/// What a chain of tracks ends on: a pad by occurrence and pad, or a via.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum End {
    Pad { occ: String, pad: String },
    Via(String),
}

/// A side's added tracks joined by contact, touching no other track,
/// whose outside contacts are exactly two items (sorted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    pub tracks: BTreeSet<String>,
    pub ends: [End; 2],
}

/// Centre-to-centre spacing under which vias of one net crowd, in the
/// larger via's diameters.
pub const REDUNDANT_VIA_PITCH: i64 = 3;

/// A via a side added, as clustering reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViaAt {
    pub id: String,
    pub net: String,
    pub at: (i64, i64),
    pub diameter_nm: i64,
    /// Its first and last copper layers, by index.
    pub span: (usize, usize),
    /// Added by ours (else theirs).
    pub ours: bool,
}

/// `added`'s tracks grouped into chains by `touch(track)`: the tracks it
/// touches and the pads and vias it ends on.
pub fn chains(
    added: &BTreeSet<String>,
    touch: &dyn Fn(&str) -> (Vec<String>, Vec<End>),
) -> Vec<Chain> {
    let mut seen: BTreeSet<&String> = BTreeSet::new();
    let mut out = Vec::new();
    for start in added {
        if !seen.insert(start) {
            continue;
        }
        let (mut tracks, mut ends, mut foreign) = (BTreeSet::new(), BTreeSet::new(), false);
        let mut todo = vec![start.clone()];
        while let Some(t) = todo.pop() {
            let (near, at) = touch(&t);
            tracks.insert(t);
            ends.extend(at);
            for n in near {
                match added.get(&n) {
                    Some(k) => {
                        if seen.insert(k) {
                            todo.push(n);
                        }
                    }
                    None => foreign = true,
                }
            }
        }
        if foreign || ends.len() != 2 {
            continue;
        }
        let mut e = ends.into_iter();
        let (Some(a), Some(b)) = (e.next(), e.next()) else {
            continue;
        };
        out.push(Chain {
            tracks,
            ends: [a, b],
        });
    }
    out
}

/// Each ours chain and theirs chain with the same two ends.
pub fn pairs(ours: &[Chain], theirs: &[Chain]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (i, o) in ours.iter().enumerate() {
        for (j, t) in theirs.iter().enumerate() {
            if o.ends == t.ends {
                out.push((i, j));
            }
        }
    }
    out
}

/// Clusters of `vias` on one net and span, each joined to another closer
/// than [`REDUNDANT_VIA_PITCH`] of the larger diameter, with at least one
/// via from each side; by index, sorted.
pub fn clusters(vias: &[ViaAt]) -> Vec<Vec<usize>> {
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut parent: Vec<usize> = (0..vias.len()).collect();
    for i in 0..vias.len() {
        for j in i + 1..vias.len() {
            let (a, b) = (&vias[i], &vias[j]);
            if a.net != b.net || a.span != b.span {
                continue;
            }
            let dx = i128::from(a.at.0) - i128::from(b.at.0);
            let dy = i128::from(a.at.1) - i128::from(b.at.1);
            let reach = i128::from(REDUNDANT_VIA_PITCH) * i128::from(a.diameter_nm.max(b.diameter_nm));
            if dx * dx + dy * dy < reach * reach {
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                parent[ri.max(rj)] = ri.min(rj);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..vias.len() {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    groups
        .into_values()
        .filter(|g| {
            g.len() > 1 && g.iter().any(|&i| vias[i].ours) && g.iter().any(|&i| !vias[i].ours)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(o: &str) -> End {
        End::Pad {
            occ: o.to_owned(),
            pad: "1".to_owned(),
        }
    }

    #[test]
    fn chains_join_a_sides_tracks_between_two_items() {
        // t1-t2 run r1:1 to c1:1; t3 runs r1:1 to a track of the base.
        let added: BTreeSet<String> = ["t1", "t2", "t3"].map(String::from).into();
        let touch = |t: &str| -> (Vec<String>, Vec<End>) {
            match t {
                "t1" => (vec!["t2".into()], vec![pad("r1")]),
                "t2" => (vec!["t1".into()], vec![pad("c1")]),
                "t3" => (vec!["base".into()], vec![pad("r1")]),
                _ => (vec![], vec![]),
            }
        };
        let c = chains(&added, &touch);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].tracks, ["t1", "t2"].map(String::from).into());
        assert_eq!(c[0].ends, [pad("c1"), pad("r1")]);
        let theirs = vec![Chain {
            tracks: ["u1".to_owned()].into(),
            ends: [pad("c1"), pad("r1")],
        }];
        assert_eq!(pairs(&c, &theirs), [(0, 0)]);
        assert!(pairs(&c, &[]).is_empty());
    }

    #[test]
    fn vias_cluster_by_net_span_and_pitch_with_both_sides() {
        let via = |id: &str, x: i64, ours: bool| ViaAt {
            id: id.into(),
            net: "gnd".into(),
            at: (x, 0),
            diameter_nm: 600_000,
            span: (0, 1),
            ours,
        };
        // 1.5 mm apart: under 3 x 0.6 mm. 5 mm: not.
        let vias = vec![
            via("a", 0, true),
            via("b", 1_500_000, false),
            via("c", 6_500_000, false),
        ];
        assert_eq!(clusters(&vias), vec![vec![0, 1]]);
        // One side's own stitching is no finding.
        let mine = vec![via("a", 0, true), via("b", 1_500_000, true)];
        assert!(clusters(&mine).is_empty());
        let mut other_span = vias.clone();
        other_span[1].span = (0, 2);
        assert!(clusters(&other_span).is_empty());
    }
}
