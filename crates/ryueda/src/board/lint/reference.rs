//! Board lint's `pcb_unreferenced` for tracks DRC doesn't judge (ryueda
//! 16.H): an outer signal track running far over a bare inner layer. DRC's
//! `drc_reference_void`, on controlled nets, is priced beside it.

use super::super::controlled::{VOID_SAMPLE_NM, reference_layers};
use super::super::drc::{Ctx, Finding};
use super::super::grid::{self, Grid};
use super::super::length::NetItems;
use super::routing::{Step, far, runs};
use crate::error::Code;
use rayon::prelude::*;
use ryu_board::geom::{Point, Rect};
use ryu_copper::measure::Verdict;
use ryu_copper::poly::Polygon;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A layer's pour pieces with their boxes, by cell.
struct Copper<'a> {
    pieces: Vec<(Rect, &'a Polygon, i64)>,
    grid: Grid,
}

impl Copper<'_> {
    fn over(&self, p: Point) -> bool {
        self.grid.near(&Rect::of_point(p)).into_iter().any(|i| {
            let (b, q, bound) = &self.pieces[i];
            p.x >= b.min.x
                && p.x <= b.max.x
                && p.y >= b.min.y
                && p.y <= b.max.y
                && q.holds(p, *bound) != Verdict::No
        })
    }
}

/// The point `d` along a run (its curves by their chords, as DRC's void
/// check samples them), given how far along each step starts.
fn along(run: &[Step], starts: &[f64], d: f64) -> Point {
    let i = starts.partition_point(|s| *s <= d).saturating_sub(1);
    let (a, b) = (run[i].from, run[i].to);
    let len = far(a, b);
    let f = if len > 0.0 {
        ((d - starts[i]) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Point::new(
        a.x + ((b.x - a.x) as f64 * f).round() as i64,
        a.y + ((b.y - a.y) as f64 * f).round() as i64,
    )
}

/// The longest stretch of a run of length `total` with `bare` true along
/// it, if longer than `most`: where it starts and how long it is, to
/// [`VOID_SAMPLE_NM`]. A stretch past `most` holds two neighbours of the
/// samples half of `most` apart, so only what lies round such a pair is
/// walked finely.
fn longest(total: f64, most: i64, bare: &dyn Fn(f64) -> bool) -> Option<(f64, f64)> {
    let fine = VOID_SAMPLE_NM as f64;
    let walk = |from: f64, to: f64, step: f64| -> Vec<(f64, f64)> {
        let k = (((to - from) / step).ceil() as i64).max(1);
        let mut out: Vec<(f64, f64)> = Vec::new();
        let mut open = false;
        for i in 0..=k {
            let d = if i == k { to } else { from + step * i as f64 };
            if !bare(d) {
                open = false;
            } else if open {
                out.last_mut().expect("open").1 = d;
            } else {
                out.push((d, d));
                open = true;
            }
        }
        out
    };
    let coarse = (most as f64 / 2.0).max(fine);
    walk(0.0, total, coarse)
        .into_iter()
        .filter(|(a, b)| b > a)
        .flat_map(|(a, b)| walk((a - coarse).max(0.0), (b + coarse).min(total), fine))
        .map(|(a, b)| (a, b - a))
        .filter(|(_, l)| *l > most as f64)
        // The longest, the first of equals.
        .reduce(|x, y| if y.1 > x.1 { y } else { x })
}

pub(crate) fn run(c: &Ctx) -> Vec<Finding> {
    let s = c.shapes;
    let n = s.n();
    // A two-layer board has no plane to ask for.
    if n < 4 {
        return Vec::new();
    }
    let (most, _) = c
        .lint
        .param(&super::name(Code::PcbUnreferenced), "run_max_nm");
    // Each net's outer tracks: a signal's, not one DRC judges.
    let poured: BTreeSet<&str> = s.pours.iter().map(|p| p.net.as_str()).collect();
    // Measured beside each other, summed in order; looked up by hash, and
    // only the nets long enough put in order.
    let lengths: Vec<Option<(usize, f64)>> = s
        .tracks
        .par_iter()
        .map(|t| {
            let l = t.layer.index(n).unwrap_or(0);
            (l == 0 || l + 1 == n).then(|| {
                (
                    l,
                    ryu_route::length::edges_f(&super::super::pairs::edges(t)),
                )
            })
        })
        .collect();
    let mut total: HashMap<(&str, usize), f64> = HashMap::new();
    for (t, x) in s.tracks.iter().zip(&lengths) {
        if let Some((l, len)) = x {
            *total.entry((t.net.as_str(), *l)).or_default() += len;
        }
    }
    let mut by: BTreeMap<(&str, usize), (f64, NetItems)> = total
        .into_iter()
        .filter(|((net, _), len)| {
            *len > most as f64
                && !net.starts_with("rail:")
                && !poured.contains(net)
                && !c.rules.target_of.contains_key(*net)
        })
        .map(|(k, len)| (k, (len, NetItems::default())))
        .collect();
    if !by.is_empty() {
        for (t, x) in s.tracks.iter().zip(&lengths) {
            if let Some((l, _)) = x
                && let Some(e) = by.get_mut(&(t.net.as_str(), *l))
            {
                e.1.tracks.push(t);
            }
        }
    }
    if by.is_empty() {
        return Vec::new();
    }
    let nets: BTreeSet<&str> = by.keys().map(|k| k.0).collect();
    let mut vias: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for v in s.vias.iter().filter(|v| nets.contains(v.net.as_str())) {
        vias.entry(&v.net).or_default().push(v);
    }
    let mut pads: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, p) in s.pads.iter().enumerate() {
        if let Some(net) = p.net.as_deref().filter(|x| nets.contains(x)) {
            pads.entry(net).or_default().push(i);
        }
    }
    for ((net, _), (_, of)) in &mut by {
        of.vias = vias.get(net).cloned().unwrap_or_default();
        of.pads = pads.get(net).cloned().unwrap_or_default();
    }
    let copper: BTreeMap<usize, Copper> = [1, n - 2]
        .into_iter()
        .map(|l| {
            let pieces: Vec<(Rect, &Polygon, i64)> = s
                .pours
                .iter()
                .filter(|p| p.layer == l)
                .flat_map(|p| {
                    let bound = p.polygons.bound;
                    p.polygons
                        .polygons
                        .iter()
                        .map(move |q| (grid::grown(&q.bounds(), bound), q, bound))
                })
                .collect();
            let grid = Grid::of(pieces.iter().map(|p| p.0));
            (l, Copper { pieces, grid })
        })
        .collect();
    let by: Vec<_> = by.into_iter().collect();
    by.par_iter()
        .flat_map_iter(|((net, l), (_, of))| {
            let under = reference_layers(*l, n)
                .first()
                .and_then(|r| copper.get(r))
                .expect("an outer layer's neighbour");
            let mut out = Vec::new();
            for run in runs(s, of) {
                let mut starts = Vec::with_capacity(run.len());
                let mut total = 0.0;
                for st in &run {
                    starts.push(total);
                    total += far(st.from, st.to);
                }
                if total <= most as f64 {
                    continue;
                }
                let bare = |d: f64| !under.over(along(&run, &starts, d));
                let Some((at, len)) = longest(total, most, &bare) else {
                    continue;
                };
                let refs: BTreeSet<String> = run
                    .iter()
                    .map(|s| format!("{}:track/{}", c.board, of.tracks[s.track].id))
                    .collect();
                let layer = super::super::file::CopperLayer::at(*l, n).short();
                let from = along(&run, &starts, at);
                let run_nm = (len + 0.5) as i64;
                out.push(super::found(
                    c,
                    Code::PcbUnreferenced,
                    refs.into_iter().collect(),
                    format!(
                        "net {net} runs {:.1} mm on {layer} from ({}, {}) mm with no copper under it, past lint's {:.1} mm",
                        len / 1e6,
                        crate::textconv::mm(from.x),
                        crate::textconv::mm(from.y),
                        most as f64 / 1e6
                    ),
                    1,
                    run_nm,
                    most,
                    "nm",
                    json!({"net": net, "layer": layer, "run_nm": run_nm}),
                ));
            }
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::rules::Rules;
    use crate::board::shapes::tests::placed_on;

    #[test]
    fn the_longest_bare_stretch_past_the_limit() {
        const MM: f64 = 1e6;
        let most = 10_000_000;
        let at = |total: f64, bare: &[(f64, f64)]| {
            longest(total * MM, most, &|d| {
                bare.iter().any(|(a, b)| d >= a * MM && d <= b * MM)
            })
            .map(|(a, l)| ((a / 1e5).round() / 10.0, (l / 1e5).round() / 10.0))
        };
        assert_eq!(at(50.0, &[]), None);
        assert_eq!(at(50.0, &[(12.0, 24.0)]), Some((12.0, 12.0)));
        assert_eq!(at(50.0, &[(12.0, 22.0)]), None, "at the limit");
        assert_eq!(at(50.0, &[(12.0, 21.0), (22.0, 31.0)]), None, "9 mm twice");
        assert_eq!(
            at(50.0, &[(1.0, 12.0), (20.0, 33.0)]),
            Some((20.0, 13.0)),
            "the longer"
        );
        assert_eq!(at(11.0, &[(0.0, 11.0)]), Some((0.0, 11.0)));
        // Wherever it starts, a stretch a sample past the limit is found.
        for i in 0..60 {
            let a = f64::from(i) * 0.17;
            assert!(at(40.0, &[(a, a + 10.3)]).is_some(), "from {a}");
        }
    }

    /// `end` mm of top track on a board of `layers`, over a pour on the
    /// layer below from x = `from` mm: the bare runs found.
    fn bare(layers: usize, end: i64, from: Option<i64>) -> Vec<i64> {
        let mm = |v: i64| v * 1_000_000;
        let (_d, base, id) = placed_on(layers, &[]);
        let net = base.boards[&id].placements.len();
        assert!(net > 0);
        let shapes = crate::board::drc::check(&base, &base.boards[&id])
            .unwrap()
            .shapes
            .clone();
        let sig = shapes
            .pads
            .iter()
            .filter_map(|p| p.net.clone())
            .find(|n| !n.starts_with("rail:"))
            .expect("a signal");
        let other = shapes
            .pads
            .iter()
            .filter_map(|p| p.net.clone())
            .find(|n| *n != sig)
            .expect("another net");
        let mut s = (*shapes).clone();
        s.pads.clear();
        s.vias.clear();
        s.holes.clear();
        s.pours.clear();
        // Two tracks end to end: a run is judged, not a track.
        for (i, (a, b)) in [(0, end / 2), (end / 2, end)].iter().enumerate() {
            let t: crate::board::file::Track = serde_json::from_value(json!({
                "net": sig, "layer": "top", "width_nm": 200_000,
                "points": [[mm(*a), mm(20)], [mm(*b), mm(20)]],
            }))
            .unwrap();
            s.tracks.push(crate::board::shapes::TrackInfo {
                id: serde_json::from_value(json!(format!("t{i}"))).unwrap(),
                net: sig.clone(),
                layer: t.layer,
                width_nm: t.width_nm,
                shape: std::sync::Arc::new(crate::board::shapes::track_shape(&t).unwrap()),
                locked: false,
            });
        }
        if let Some(x) = from {
            let polygons = ryu_copper::poly::merge_layer(
                &ryu_copper::poly::flatten_shape(
                    // From `x` to 45 mm, 40 mm high.
                    &crate::board::testing::rect(
                        Point::new(mm(x + 45) / 2, mm(20)),
                        mm(45 - x),
                        mm(40),
                    ),
                    &ryu_copper::fill::opts(),
                ),
                &[],
            );
            let r = Rules::from_parts(
                std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
                None,
                Default::default(),
            );
            s.pours.push(crate::board::pour::PourInfo {
                id: serde_json::from_value(json!("p")).unwrap(),
                net: other,
                whole: true,
                layer: 1,
                rules: r.pour(&crate::board::pour::Pour::whole(
                    "gnd",
                    crate::board::file::CopperLayer::Inner(1),
                )),
                polygons,
                drawn: Default::default(),
                regions: vec![],
                places: vec![],
                islands_removed: 0,
                uncertain: vec![],
                thermals: vec![],
                tiled: Default::default(),
                grown: Default::default(),
            });
        }
        let b = &base.boards[&id];
        let conn = std::sync::Arc::new(crate::board::connect::connect("b", &s));
        crate::board::drc::check_with(&base, b, s.into(), conn, None, None, None)
            .unwrap()
            .lint
            .iter()
            .filter(|f| f.code == Code::PcbUnreferenced)
            .map(|f| f.details["run_nm"].as_i64().unwrap() / 100_000)
            .collect()
    }

    #[test]
    fn a_track_far_over_a_bare_layer() {
        assert_eq!(bare(4, 40, Some(12)), [119]);
        assert!(bare(4, 40, Some(9)).is_empty());
        assert_eq!(bare(4, 40, None), [400], "no pour at all");
        assert!(bare(4, 10, None).is_empty(), "at the limit");
        assert!(bare(2, 40, None).is_empty(), "two layers");
    }
}
