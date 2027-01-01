//! Duplicate work in a merge (#1362, design 1380): copper both sides
//! added for the same job. Two chains of tracks, one from each side,
//! between the same two pads or vias, or vias of one net crowded
//! together with one from each side. Legal, so DRC is silent; only both
//! sides adding it in one merge says it was duplicated, so the finding
//! is the merge's, a `board_redundant` warning with repairs that drop a
//! side's files.

use super::drc::BoardCheck;
use super::layout::Key;
use crate::id::Id;
use crate::validate::Sides;
use ryu_copper::connect::Node;
use ryu_session::fresh::Files;
use serde_json::{Value, json};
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

/// What a track touches: other tracks, and the pads and vias it ends on.
pub type Touch<'a> = dyn Fn(&str) -> (Vec<String>, Vec<End>) + 'a;

/// `added`'s tracks grouped into chains by `touch(track)`: the tracks it
/// touches and the pads and vias it ends on.
pub fn chains(added: &BTreeSet<String>, touch: &Touch) -> Vec<Chain> {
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
            let reach =
                i128::from(REDUNDANT_VIA_PITCH) * i128::from(a.diameter_nm.max(b.diameter_nm));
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

/// The IDs of board `board`'s `folder` files (tracks, vias) each side
/// added that the base and the other side lack and the merge kept:
/// `[ours, theirs]`. A file both sides added is one file to Git.
pub fn added(board: &Id, folder: &str, sides: &Sides, merged: &Files) -> [BTreeSet<String>; 2] {
    let dir = format!("boards/{board}/{folder}/");
    let of = |mine: &Files, other: &Files| -> BTreeSet<String> {
        mine.keys()
            .filter_map(|p| {
                let id = p.strip_prefix(&dir)?.strip_suffix(".json")?;
                (!id.contains('/')
                    && !sides.base.contains_key(p)
                    && !other.contains_key(p)
                    && merged.contains_key(p))
                .then(|| id.to_owned())
            })
            .collect()
    };
    [
        of(&sides.ours, &sides.theirs),
        of(&sides.theirs, &sides.ours),
    ]
}

/// What track `t` touches in the merged board's copper: other tracks, and
/// the pads and vias it lands on.
fn touching(check: &BoardCheck, t: &str) -> (Vec<String>, Vec<End>) {
    let key = Key::Track(t.to_owned());
    let copper = &check.conn.copper;
    let (mut tracks, mut ends) = (BTreeSet::new(), BTreeSet::new());
    for i in 0..copper.pieces(&key) {
        for n in copper.contacts(&Node::Piece(key.clone(), i)) {
            match n {
                Node::Piece(Key::Track(o), _) if o != t => {
                    tracks.insert(o);
                }
                Node::Piece(Key::Pad { occ, pad, .. }, _)
                | Node::Hole(Key::PadDrill { occ, pad }) => {
                    ends.insert(End::Pad { occ, pad });
                }
                Node::Piece(Key::Via(v, _), _) | Node::Hole(Key::ViaDrill(v)) => {
                    ends.insert(End::Via(v));
                }
                _ => {}
            }
        }
    }
    (tracks.into_iter().collect(), ends.into_iter().collect())
}

/// The tracks of the merged board whose copper lands on a pad of
/// occurrence `occ` (ryueda 22.A: what a dropped duplicate brought).
pub fn tracks_on(check: &BoardCheck, occ: &str) -> BTreeSet<String> {
    check
        .shapes
        .tracks
        .iter()
        .map(|t| t.id.to_string())
        .filter(|t| {
            touching(check, t)
                .1
                .iter()
                .any(|e| matches!(e, End::Pad { occ: o, .. } if o == occ))
        })
        .collect()
}

/// An end's reference, as DRC names it.
fn end_ref(check: &BoardCheck, e: &End) -> String {
    let key = match e {
        End::Via(v) => Key::ViaDrill(v.clone()),
        End::Pad { occ, pad } => Key::PadDrill {
            occ: occ.clone(),
            pad: pad.clone(),
        },
    };
    check.conn.built.reference(&key)
}

/// One `board_redundant` item: its ID hashes its sorted refs.
fn item(
    board: &Id,
    mut refs: Vec<String>,
    files: [Vec<String>; 2],
    unit: &str,
    message: String,
) -> Value {
    refs.sort();
    refs.dedup();
    let mut h = blake3::Hasher::new();
    for r in &refs {
        h.update(r.as_bytes());
        h.update(b"\0");
    }
    let hash = h.finalize().to_hex()[..16].to_owned();
    let all: Vec<String> = files
        .iter()
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut x = crate::validate::item(
        format!("redundant:{board}/{hash}"),
        "board_redundant",
        all,
        json!({"board": board, "refs": refs}),
        "both",
        message,
    );
    let id = x["id"].as_str().unwrap_or_default().to_owned();
    x["message"] = json!(crate::duplicate::settled_by(
        x["message"].as_str().unwrap_or_default(),
        &id
    ));
    x["sides"] = json!({"ours": files[0], "theirs": files[1]});
    x["added"] = json!({"ours": files[0].len(), "theirs": files[1].len(), "unit": unit});
    x
}

/// `drop_ours` and `drop_theirs` for item `x`: that side's files removed
/// (the base has none of them), the one with fewer files first,
/// `drop_theirs` on a tie, each with what the board would still find
/// that its check now doesn't (`leaves`).
fn plan(
    root: &std::path::Path,
    board: &Id,
    check: &BoardCheck,
    x: &mut Value,
    sides: &Sides,
    merged: &Files,
) {
    let side = |k: &str| -> Vec<String> {
        x["sides"][k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(str::to_owned))
            .collect()
    };
    let (o, t) = (side("ours"), side("theirs"));
    let drop = |name: &str, files: &[String]| {
        json!({
            "id": format!("drop_{name}"),
            "summary": format!("drop {name}' {} file(s): the other side's copper stays", files.len()),
            "writes": files.iter().map(|p| json!({"path": p, "change": "removed"})).collect::<Vec<_>>(),
        })
    };
    let mut repairs = if o.len() < t.len() {
        vec![drop("ours", &o), drop("theirs", &t)]
    } else {
        vec![drop("theirs", &t), drop("ours", &o)]
    };
    let all = check.uncapped();
    let now: BTreeSet<&str> = all
        .iter()
        .filter(|f| f.is_error())
        .map(|f| f.id.as_str())
        .collect();
    for r in &mut repairs {
        let left = super::clash::leaves(root, merged, board, r, sides, &|f| {
            now.contains(f.id.as_str())
        });
        r["leaves"] = json!(left);
    }
    x["repairs"] = json!(repairs);
    let now: BTreeSet<String> = now.into_iter().map(str::to_owned).collect();
    super::clash::withhold(x, &now);
}

/// Board `board`'s duplicate work in the merge (#1362), from its merged
/// check and the sides' files, each with its repairs planned.
pub fn judge(
    root: &std::path::Path,
    board: &Id,
    check: &BoardCheck,
    sides: &Sides,
    merged: &Files,
) -> Vec<Value> {
    let mut out = found(board, check, sides, merged);
    for x in &mut out {
        plan(root, board, check, x, sides, merged);
    }
    out
}

/// [`judge`]'s items, unplanned.
fn found(board: &Id, check: &BoardCheck, sides: &Sides, merged: &Files) -> Vec<Value> {
    let mut out = Vec::new();
    let path = |folder: &str, id: &str| format!("boards/{board}/{folder}/{id}.json");
    let tracks = super::file::TRACKS;
    let [ours_t, theirs_t] = added(board, tracks, sides, merged);
    if !ours_t.is_empty() && !theirs_t.is_empty() {
        // Each side's chains, the other side's tracks unseen: both end on
        // the same pads, where their copper meets.
        let to = |t: &str| -> (Vec<String>, Vec<End>) {
            let (near, ends) = touching(check, t);
            (
                near.into_iter().filter(|n| !theirs_t.contains(n)).collect(),
                ends,
            )
        };
        let tt = |t: &str| -> (Vec<String>, Vec<End>) {
            let (near, ends) = touching(check, t);
            (
                near.into_iter().filter(|n| !ours_t.contains(n)).collect(),
                ends,
            )
        };
        let (co, ct) = (chains(&ours_t, &to), chains(&theirs_t, &tt));
        for (i, j) in pairs(&co, &ct) {
            let (o, t) = (&co[i], &ct[j]);
            let mut refs: Vec<String> = o
                .tracks
                .iter()
                .chain(&t.tracks)
                .map(|x| format!("{board}:track/{x}"))
                .collect();
            let (a, b) = (end_ref(check, &o.ends[0]), end_ref(check, &o.ends[1]));
            refs.extend([a.clone(), b.clone()]);
            out.push(item(
                board,
                refs,
                [
                    o.tracks.iter().map(|x| path(tracks, x)).collect(),
                    t.tracks.iter().map(|x| path(tracks, x)).collect(),
                ],
                "tracks",
                format!(
                    "board {board}: both sides routed {a} to {b} (ours {} track(s), theirs {}): duplicate work? drop one side's",
                    o.tracks.len(),
                    t.tracks.len()
                ),
            ));
        }
    }
    let vias_dir = super::file::VIAS;
    let [ours_v, theirs_v] = added(board, vias_dir, sides, merged);
    if !ours_v.is_empty() && !theirs_v.is_empty() {
        let vias: Vec<ViaAt> = check
            .shapes
            .vias
            .iter()
            .filter(|v| ours_v.contains(v.id.as_str()) || theirs_v.contains(v.id.as_str()))
            .map(|v| ViaAt {
                id: v.id.to_string(),
                net: v.net.clone(),
                at: (v.at.x, v.at.y),
                diameter_nm: v.diameter_nm,
                span: (v.from, v.to),
                ours: ours_v.contains(v.id.as_str()),
            })
            .collect();
        for g in clusters(&vias) {
            let side = |ours: bool| -> Vec<String> {
                g.iter()
                    .filter(|&&i| vias[i].ours == ours)
                    .map(|&i| path(vias_dir, &vias[i].id))
                    .collect()
            };
            let (o, t) = (side(true), side(false));
            let message = format!(
                "board {board}: both sides added vias of net {} within {REDUNDANT_VIA_PITCH} diameters of each other (ours {}, theirs {}): duplicate work? drop one side's",
                // By its name, as DRC names nets (#1757).
                check
                    .shapes
                    .net_names
                    .get(&vias[g[0]].net)
                    .unwrap_or(&vias[g[0]].net),
                o.len(),
                t.len()
            );
            out.push(item(
                board,
                g.iter()
                    .map(|&i| format!("{board}:via/{}", vias[i].id))
                    .collect(),
                [o, t],
                "vias",
                message,
            ));
        }
    }
    out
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

    #[test]
    fn a_sides_added_files_are_its_own() {
        let f = |paths: &[&str]| -> ryu_session::fresh::Files {
            paths
                .iter()
                .map(|p| (p.to_string(), b"{}".to_vec().into()))
                .collect()
        };
        let sides = crate::validate::Sides {
            base: f(&["boards/m/tracks/t0.json"]),
            ours: f(&[
                "boards/m/tracks/t0.json",
                "boards/m/tracks/a.json",
                "boards/m/tracks/both.json",
            ]),
            theirs: f(&[
                "boards/m/tracks/t0.json",
                "boards/m/tracks/b.json",
                "boards/m/tracks/both.json",
            ]),
        };
        let merged = f(&[
            "boards/m/tracks/t0.json",
            "boards/m/tracks/a.json",
            "boards/m/tracks/b.json",
            "boards/m/tracks/both.json",
        ]);
        let id = crate::id::Id::parse("m", "board").unwrap();
        assert_eq!(
            added(&id, "tracks", &sides, &merged),
            [
                BTreeSet::from(["a".to_owned()]),
                BTreeSet::from(["b".to_owned()]),
            ]
        );
    }
}

#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    fn via() -> impl Strategy<Value = ViaAt> {
        (
            0u8..6,
            0i64..20,
            0i64..20,
            1i64..4,
            0usize..2,
            any::<bool>(),
            0u8..2,
        )
            .prop_map(|(id, x, y, d, span, ours, net)| ViaAt {
                id: format!("v{id}"),
                net: format!("n{net}"),
                at: (x * 500_000, y * 500_000),
                diameter_nm: d * 300_000,
                span: (0, span + 1),
                ours,
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn every_cluster_is_both_sides_one_net_one_span(vias in proptest::collection::vec(via(), 0..12)) {
            for g in clusters(&vias) {
                prop_assert!(g.iter().any(|&i| vias[i].ours));
                prop_assert!(g.iter().any(|&i| !vias[i].ours));
                prop_assert!(g.iter().all(|&i| vias[i].net == vias[g[0]].net));
                prop_assert!(g.iter().all(|&i| vias[i].span == vias[g[0]].span));
            }
            // One side alone never crowds.
            let mine: Vec<ViaAt> = vias.iter().cloned().map(|mut v| { v.ours = true; v }).collect();
            prop_assert!(clusters(&mine).is_empty());
        }

        #[test]
        fn clusters_dont_hang_on_order(vias in proptest::collection::vec(via(), 0..10)) {
            type Seen = BTreeSet<(String, (i64, i64), bool)>;
            let as_sets = |v: &[ViaAt]| -> BTreeSet<Seen> {
                clusters(v)
                    .into_iter()
                    .map(|g| g.into_iter().map(|i| (v[i].net.clone(), v[i].at, v[i].ours)).collect())
                    .collect()
            };
            let mut rev = vias.clone();
            rev.reverse();
            prop_assert_eq!(as_sets(&vias), as_sets(&rev));
        }

        #[test]
        fn no_added_tracks_no_chains(n in 0usize..4) {
            let none: BTreeSet<String> = BTreeSet::new();
            let touch = |_: &str| (vec![], vec![End::Via(format!("v{n}"))]);
            prop_assert!(chains(&none, &touch).is_empty());
            let one = vec![Chain {
                tracks: ["t".to_owned()].into(),
                ends: [End::Via("a".into()), End::Via("b".into())],
            }];
            prop_assert!(pairs(&one, &[]).is_empty());
            prop_assert!(pairs(&[], &one).is_empty());
        }
    }
}
