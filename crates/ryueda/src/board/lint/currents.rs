//! Board lint's rules on what a net's copper carries (ryueda 16.H): its
//! vias a connection, and a rail's tracks for the current they feed.
//! Whole-board rules: a pour's refill moves them too.

use super::super::connect::Connectivity;
use super::super::drc::{Ctx, Finding};
use super::super::layout::Key;
use super::super::pi::{self, Rail};
use super::super::rules::Rules;
use super::super::shapes::BoardShapes;
use crate::error::Code;
use ryu_copper::connect::Node;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn run(c: &Ctx) -> Vec<Finding> {
    let mut out = vias(c);
    out.extend(widths(c));
    out
}

/// `pcb_vias_per_net`: a signal net with more vias than
/// `per_connection_max` a connection (its pads less one). A rail's or a
/// poured net's vias stitch, and a net with a `vias_max` is DRC's.
fn vias(c: &Ctx) -> Vec<Finding> {
    let joined = connections(c.shapes);
    let most = c
        .lint
        .param(&super::name(Code::PcbViasPerNet), "per_connection_max");
    let mut of: BTreeMap<&str, i64> = BTreeMap::new();
    for v in &c.shapes.vias {
        *of.entry(&v.net).or_default() += 1;
    }
    // Every net has a connection at the least.
    let least = most.least();
    of.retain(|n, k| *k > least && !n.starts_with("rail:"));
    if of.is_empty() {
        return Vec::new();
    }
    of.into_iter()
        .filter_map(|(net, vias)| {
            let connections = joined.get(net).copied().unwrap_or(1);
            let allowed = most.value(|| c.subjects.net(net)) * connections;
            if vias <= allowed || stitched(c.shapes, c.rules, net) {
                return None;
            }
            Some(super::found(
                c,
                Code::PcbViasPerNet,
                vec![format!("{}:net:{net}", c.board)],
                format!(
                    "net {net} has {vias} vias for {connections} connection{}, past lint's {allowed}",
                    if connections == 1 { "" } else { "s" }
                ),
                vias - allowed,
                vias,
                allowed,
                "count",
                json!({"net": net, "vias": vias, "allowed": allowed}),
            ))
        })
        .collect()
}

/// Each net's connections: its pads less one, one at the least.
pub(crate) fn connections(s: &BoardShapes) -> BTreeMap<&str, i64> {
    let mut pads: BTreeMap<&str, i64> = BTreeMap::new();
    for n in s.pads.iter().filter_map(|p| p.net.as_deref()) {
        *pads.entry(n).or_default() += 1;
    }
    pads.values_mut().for_each(|p| *p = (*p - 1).max(1));
    pads
}

/// Whether a net's vias stitch, a rail's or a poured net's, or are DRC's
/// to count, by its `vias_max`.
pub(crate) fn stitched(s: &BoardShapes, rules: &Rules, net: &str) -> bool {
    net.starts_with("rail:")
        || s.pours.iter().any(|p| p.net == net)
        || rules.vias_max_of(&rules.subject_net(Some(net))).is_some()
}

/// What each track of a rail alone feeds, amps, by its ID: the loads its
/// removal cuts from every source. A track beside another way (a pour, a
/// second track) alone feeds nothing, and is PI's to judge: it solves how
/// the current shares. One depth-first walk from each source: what hangs
/// under a node with no way back above it is cut off with it.
fn fed(conn: &Connectivity, board: &str, rail: &Rail) -> BTreeMap<String, f64> {
    let keys = |pad: &str| -> Vec<Key> {
        conn.built
            .keys_named(&format!("{board}:{pad}"))
            .filter(|k| matches!(k, Key::Pad { .. }))
            .cloned()
            .collect()
    };
    let sources: BTreeSet<Key> = rail.sources.iter().flat_map(|(p, _)| keys(p)).collect();
    let mut loads: BTreeMap<Key, f64> = BTreeMap::new();
    for l in &rail.loads {
        // A through pad has copper on each layer, all one by its hole.
        if let Some(k) = keys(&l.pad).into_iter().next() {
            *loads.entry(k).or_default() += l.amps;
        }
    }
    struct At {
        node: Node<Key>,
        parent: usize,
        next: std::vec::IntoIter<Node<Key>>,
        /// The least number a way from here or under it leads back to.
        low: usize,
        /// The loads at and under it, and whether a source is.
        amps: f64,
        source: bool,
        /// The loads under it that only it joins to the rest.
        alone: f64,
    }
    let mut seen: BTreeMap<Node<Key>, usize> = BTreeMap::new();
    let mut all: Vec<At> = Vec::new();
    let mut out = BTreeMap::new();
    let enter = |node: Node<Key>, parent: usize, me: usize| {
        let key = match &node {
            Node::Piece(k, _) => Some(k),
            Node::Hole(_) => None,
        };
        At {
            next: conn.copper.contacts(&node).into_iter(),
            parent,
            low: me,
            amps: key.and_then(|k| loads.get(k)).copied().unwrap_or(0.0),
            source: key.is_some_and(|k| sources.contains(k)),
            alone: 0.0,
            node,
        }
    };
    for s in &sources {
        let root = Node::Piece(s.clone(), 0);
        if seen.contains_key(&root) {
            continue;
        }
        let first = all.len();
        seen.insert(root.clone(), first);
        all.push(enter(root, first, first));
        let mut at = first;
        loop {
            if let Some(n) = all[at].next.next() {
                match seen.get(&n) {
                    Some(&k) if k != all[at].parent => all[at].low = all[at].low.min(k),
                    Some(_) => {}
                    None => {
                        let me = all.len();
                        seen.insert(n.clone(), me);
                        all.push(enter(n, at, me));
                        at = me;
                    }
                }
                continue;
            }
            if let Node::Piece(Key::Track(id), _) = &all[at].node
                && all[at].alone > 0.0
            {
                *out.entry(id.clone()).or_insert(0.0) += all[at].alone;
            }
            if at == first {
                break;
            }
            let (up, low, amps, source) =
                (all[at].parent, all[at].low, all[at].amps, all[at].source);
            let p = &mut all[up];
            if low >= up && !source {
                p.alone += amps;
            }
            p.low = p.low.min(low);
            p.amps += amps;
            p.source |= source;
            at = up;
        }
    }
    out
}

/// The width, nanometres, IPC-2221 asks of a track of copper `t_nm` thick
/// carrying `amps` at a rise of `rise_c` °C: [`pi::capacity`] turned about.
fn width_for(amps: f64, t_nm: i64, rise_c: f64, outer: bool) -> f64 {
    const MIL_NM: f64 = 25_400.0;
    let k = pi::capacity(1.0, rise_c, outer);
    let area = ryu_math::pow(amps / k, 1.0 / 0.725);
    area * MIL_NM * MIL_NM / t_nm.max(1) as f64
}

/// `pcb_width_for_current`: a rail's track narrower than IPC-2221's width,
/// with a margin, for the loads it alone feeds, on the rails PI has the
/// data for.
fn widths(c: &Ctx) -> Vec<Finding> {
    if c.rails.is_empty() {
        return Vec::new();
    }
    let code = super::name(Code::PcbWidthForCurrent);
    let rises = c.lint.param(&code, "rise_c");
    let margins = c.lint.param(&code, "margin_per_mille");
    let n = c.shapes.n();
    let th = pi::thicknesses(&c.stackup);
    let mut out = Vec::new();
    for rail in &c.rails {
        let fed = fed(c.conn, c.board, rail);
        for t in c.shapes.tracks.iter().filter(|t| t.net == rail.net) {
            let Some(&amps) = fed.get(t.id.as_str()) else {
                continue;
            };
            let l = t.layer.index(n).unwrap_or(0);
            let thick = th.get(l).copied().unwrap_or(35_000);
            let me = format!("{}:track/{}", c.board, t.id);
            let of = || c.subjects.object(&me).unwrap_or_default();
            let (rise, margin) = (rises.value(of), margins.value(of));
            let need = width_for(amps, thick, rise as f64, l == 0 || l + 1 == n);
            let needed = (need * margin as f64 / 1000.0).ceil() as i64;
            if t.width_nm >= needed {
                continue;
            }
            let ma = (amps * 1000.0).round() as i64;
            out.push(super::found(
                c,
                Code::PcbWidthForCurrent,
                vec![format!("{}:track/{}", c.board, t.id)],
                format!(
                    "rail {}'s track {} is {} wide for {ma} mA, under the {} a {rise} °C rise takes",
                    rail.name,
                    t.id,
                    crate::textconv::mm(t.width_nm),
                    crate::textconv::mm(needed)
                ),
                1,
                t.width_nm,
                needed,
                "nm",
                json!({
                    "net": t.net,
                    "width_nm": t.width_nm,
                    "needed_nm": needed,
                    "current_ma": ma,
                }),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::routing::tests::{Laid, found, of};
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    #[test]
    fn vias_past_two_a_connection() {
        let judge = |n: i64, pads: &[(i64, i64)], rules| {
            let v: Vec<(i64, i64)> = (0..n).map(|i| (i * 1000, 20_000)).collect();
            of(
                &found(Laid {
                    pads,
                    vias: &v,
                    rules,
                    ..Laid::default()
                }),
                Code::PcbViasPerNet,
            )
        };
        let two = &[(0, 0), (4000, 0)];
        assert!(judge(2, two, None).is_empty());
        assert_eq!(judge(3, two, None), [(1, 3)]);
        assert_eq!(judge(5, two, None), [(3, 5)]);
        let three = &[(0, 0), (4000, 0), (8000, 0)];
        assert!(judge(4, three, None).is_empty());
        assert_eq!(judge(5, three, None), [(1, 5)]);
        let max = r#"{"defaults":{"vias_max":2}}"#;
        assert!(judge(3, two, Some(max)).is_empty(), "DRC's");
    }

    #[test]
    fn ipc_2221s_width_is_its_capacity_turned_about() {
        // 1 A at 10 °C on 35 µm outside is 0.3 mm (IPC-2221's chart), and
        // about 0.78 mm inside.
        let w = width_for(1.0, 35_000, 10.0, true);
        assert!((295_000.0..305_000.0).contains(&w), "{w}");
        let within = width_for(1.0, 35_000, 10.0, false);
        assert!((770_000.0..790_000.0).contains(&within), "{within}");
        let area = (w / 25_400.0) * (35_000.0 / 25_400.0);
        assert!((pi::capacity(area, 10.0, true) - 1.0).abs() < 1e-9);
    }

    /// A rail from J1 to U1 (1 A) and U2 (0.5 A), a stub to C1, and beside
    /// U3 (2 A) two tracks: what each alone feeds.
    #[test]
    fn a_track_alone_feeds_what_its_removal_cuts_off() {
        let mut s = board(60 * MM, 40 * MM);
        s.id = "b".into();
        let size = (MM, MM);
        for (occ, x, y) in [
            ("j1", 5, 5),
            ("u1", 25, 5),
            ("u2", 45, 5),
            ("c1", 25, 15),
            ("u3", 5, 25),
        ] {
            s.smd(occ, "1", (x * MM, y * MM), size, Some("rail:v"));
        }
        let mut lay = |id: &str, p: &[(i64, i64)]| {
            let p: Vec<_> = p.iter().map(|(x, y)| (x * MM, y * MM)).collect();
            s.track(id, "rail:v", CopperLayer::Top, 200 * UM, &p);
        };
        lay("t1", &[(5, 5), (15, 5)]);
        lay("t2", &[(15, 5), (25, 5)]);
        lay("t3", &[(25, 5), (45, 5)]);
        lay("t4", &[(25, 5), (25, 15)]);
        lay("t5", &[(5, 5), (2, 15), (5, 25)]);
        lay("t6", &[(5, 5), (8, 15), (5, 25)]);
        let conn = crate::board::connect::connect("b", &s);
        let name = |occ: &str| {
            let p = s.pads.iter().find(|p| p.occurrence == occ).unwrap();
            p.reference.split_once(':').unwrap().1.to_owned()
        };
        let tap = |occ: &str| pi::tap(s.pads.iter().find(|p| p.occurrence == occ).unwrap(), 2);
        let load = |occ: &str, amps: f64| pi::Load {
            pad: name(occ),
            tap: tap(occ),
            amps,
            shared: false,
        };
        let rail = |sources: &[&str]| Rail {
            net: "rail:v".into(),
            name: "+V".into(),
            volts: 5.0,
            sources: sources.iter().map(|o| (name(o), tap(o))).collect(),
            loads: vec![load("u1", 1.0), load("u2", 0.5), load("u3", 2.0)],
        };
        let got = |sources: &[&str]| -> Vec<(String, f64)> {
            fed(&conn, "b", &rail(sources)).into_iter().collect()
        };
        let want = |v: &[(&str, f64)]| -> Vec<(String, f64)> {
            v.iter().map(|(t, a)| ((*t).to_owned(), *a)).collect()
        };
        assert_eq!(got(&["j1"]), want(&[("t1", 1.5), ("t2", 1.5), ("t3", 0.5)]));
        // Fed from both ends, only what neither end reaches without it.
        assert_eq!(got(&["j1", "u2"]), want(&[]));
        assert!(got(&[]).is_empty());
    }
}
