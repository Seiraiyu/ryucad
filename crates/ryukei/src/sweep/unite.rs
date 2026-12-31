//! A region of overlapping loops by the nonzero winding rule (design 1529,
//! plan 55.A): the loops a font draws a glyph with may touch, cross, or
//! lie one inside another the same way round, and the region is every
//! point they wind about. Built from the kernel's certified 2D pieces
//! only: `intersect2`'s crossings, `winding2`'s winding numbers,
//! `ValidProfile::new`'s checks.
//!
//! A segment the union leaves whole keeps its key; a piece of a cut one
//! takes `derive(key, UnitedPiece, [segment, place])`. A loop that is an
//! input loop keeps its key, any other `derive(key, UnitedLoop, [least
//! segment key])`. Every refusal names input keys: what can't be
//! certified is `Touching`, a winding that can't be is `Degenerate`.

use super::area;
use super::nest;
use super::profile::{self, Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile};
use super::separate;
use crate::geom::Line2;
use crate::geom::chain2::Chain2;
use crate::geom::intersect2::{self, Meet2};
use crate::geom::winding2::winding;
use crate::geom::{Curve2, Frame, Point2, Vector2};
use crate::name::{Derive, Name, OpKey, Role, SweepRole};
use crate::tol::LINEAR_RESOLUTION;
use crate::work::{self, Meter, Work};
use crate::{Error, ProfileError};
use std::collections::BTreeMap;

/// A union's profile, and where each of its segments came from.
#[derive(Clone, Debug, PartialEq)]
pub struct United {
    pub profile: ValidProfile,
    /// Each segment's key, to its input segment's key and its place along
    /// it (`0` for a whole segment).
    pub sources: BTreeMap<SegmentKey, (SegmentKey, usize)>,
}

/// [`unite_loops_with`] with no cancel and no budget.
pub fn unite_loops(key: OpKey, frame: Frame, loops: Vec<Loop>) -> Result<United, Error> {
    unite_loops_with(key, frame, loops, &Work::unlimited())
}

/// The profile of `{p : winding(p) ≠ 0}` about `loops`, which may be in
/// any orientation and touch, cross or overlap. Refused as
/// [`ValidProfile::new`] refuses a profile for its structure, segments,
/// closure and size box; then `Touching` (input keys) where crossings
/// can't be certified or the region's loops would touch, `Degenerate`
/// where a winding can't be, `Empty` when nothing is wound about.
pub fn unite_loops_with(
    key: OpKey,
    frame: Frame,
    loops: Vec<Loop>,
    work: &Work,
) -> Result<United, Error> {
    work::run(work, |m| unite_in(key, Profile { frame, loops }, m))
}

fn unite_in(key: OpKey, profile: Profile, m: &Meter<'_>) -> Result<United, Error> {
    profile::check_loops(&profile)?;
    let chains: Vec<Vec<Chain2>> = profile
        .loops
        .iter()
        .map(|l| {
            l.segments
                .iter()
                .map(|s| Chain2::new(&s.curve, s.t0, s.t1))
                .collect()
        })
        .collect();
    let flat: Vec<Chain2> = chains.iter().flatten().cloned().collect();
    let mut groups = Vec::with_capacity(profile.loops.len());
    let mut first = 0;
    for l in &profile.loops {
        groups.push((first, l.segments.len(), true));
        first += l.segments.len();
    }
    if separate::first_touching(&flat, &groups).is_none() {
        return apart(profile, &chains);
    }
    arrangement(key, profile, &chains, m)
}

/// Loops no two of which touch: each kept iff exactly one of its sides
/// is wound about, by the nesting tree.
fn apart(profile: Profile, chains: &[Vec<Chain2>]) -> Result<United, Error> {
    let mut signs = Vec::with_capacity(profile.loops.len());
    for l in &profile.loops {
        let a = area::signed_area(&l.segments).ok_or(degenerate(l.key))?;
        signs.push(if a > 0.0 { 1i64 } else { -1 });
    }
    let points: Vec<Vector2> = profile
        .loops
        .iter()
        .map(|l| l.segments[0].start().to_vector())
        .collect();
    let refs: Vec<&[Chain2]> = chains.iter().map(Vec::as_slice).collect();
    let places = nest::places(&refs, &points).map_err(|i| degenerate(profile.loops[i].key))?;
    let mut outside: Vec<Option<i64>> = vec![None; places.len()];
    fn out(i: usize, places: &[nest::Place], signs: &[i64], memo: &mut [Option<i64>]) -> i64 {
        if let Some(w) = memo[i] {
            return w;
        }
        let w = match places[i].parent {
            None => 0,
            Some(p) => out(p, places, signs, memo) + signs[p],
        };
        memo[i] = Some(w);
        w
    }
    let Profile { frame, loops } = profile;
    let kept: Vec<Loop> = loops
        .into_iter()
        .enumerate()
        .filter(|(i, _)| {
            let o = out(*i, &places, &signs, &mut outside);
            (o == 0) != (o + signs[*i] == 0)
        })
        .map(|(_, l)| l)
        .collect();
    let sources = kept
        .iter()
        .flat_map(|l| &l.segments)
        .map(|s| (s.key, (s.key, 0)))
        .collect();
    let profile = ValidProfile::new(Profile { frame, loops: kept })?;
    Ok(United { profile, sources })
}

fn arrangement(
    key: OpKey,
    profile: Profile,
    chains: &[Vec<Chain2>],
    m: &Meter<'_>,
) -> Result<United, Error> {
    let segs: Vec<&Segment> = profile.loops.iter().flat_map(|l| &l.segments).collect();
    let owner: Vec<usize> = profile
        .loops
        .iter()
        .enumerate()
        .flat_map(|(i, l)| std::iter::repeat_n(i, l.segments.len()))
        .collect();
    let (cuts, overlaps) = cuts_of(&segs, m)?;
    let mut pieces = cut(&segs, &cuts);
    for p in &mut pieces {
        let s = segs[p.seg].key;
        p.segment.key = if p.whole {
            s
        } else {
            SegmentKey(
                Name::derive(
                    key,
                    Role::Sweep(SweepRole::UnitedPiece),
                    &[Name::from_u128(s.0), Name::from_u128(p.index as u128)],
                )
                .to_u128(),
            )
        };
    }
    let ends = vertices(&pieces);
    let groups = stretches(&pieces, &ends, &overlaps);
    let all = Boxes::new(&pieces);
    let rings: Vec<(Vector2, Vector2)> = chains.iter().map(|c| ring_box(c)).collect();
    // Each kept stretch: its first piece, turned so the region is on its left.
    let mut kept: Vec<(Segment, usize, usize, usize)> = Vec::new(); // (segment, from, to, piece)
    // Each group's sides, in parallel, gathered in order (design 669's
    // ordered sum): the first that can't be classified is refused.
    let found = m.par_map(&groups, |m, g| {
        sides(g[0], &pieces, g, (chains, &rings), &all, m)
    });
    for (g, found) in groups.iter().zip(found) {
        let i = g[0];
        let (l, r) = found.ok_or_else(|| degenerate(profile.loops[owner[pieces[i].seg]].key))?;
        if (l == 0) == (r == 0) {
            continue;
        }
        let s = &pieces[i].segment;
        let [a, b] = ends[i];
        if l == 0 {
            kept.push((
                Segment {
                    t0: s.t1,
                    t1: s.t0,
                    ..s.clone()
                },
                b,
                a,
                i,
            ));
        } else {
            kept.push((s.clone(), a, b, i));
        }
    }
    kept.sort_by_key(|k| k.0.key);
    let mut leaving: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (k, e) in kept.iter().enumerate() {
        leaving.entry(e.1).or_default().push(k);
    }
    let source = |k: &(Segment, usize, usize, usize)| segs[pieces[k.3].seg].key;
    let mut used = vec![false; kept.len()];
    let mut loops: Vec<Loop> = Vec::new();
    let mut sources = BTreeMap::new();
    // Each made loop's key, to the input loop its first segment came from.
    let mut origins: BTreeMap<LoopKey, LoopKey> = BTreeMap::new();
    for start in 0..kept.len() {
        if used[start] {
            continue;
        }
        let mut chain = vec![start];
        used[start] = true;
        let first = kept[start].1;
        let mut at = kept[start].2;
        while at != first {
            let next = leaving
                .get(&at)
                .and_then(|v| v.iter().copied().find(|&k| !used[k]))
                .ok_or_else(|| {
                    let s = source(&kept[*chain.last().expect("one")]);
                    touching(s, s)
                })?;
            used[next] = true;
            chain.push(next);
            at = kept[next].2;
        }
        let least = chain
            .iter()
            .copied()
            .min_by_key(|&k| kept[k].0.key)
            .expect("one");
        let r = chain.iter().position(|&k| k == least).expect("in it");
        chain.rotate_left(r);
        let segments: Vec<Segment> = chain.iter().map(|&k| kept[k].0.clone()).collect();
        for &k in &chain {
            let p = &pieces[kept[k].3];
            sources.insert(kept[k].0.key, (source(&kept[k]), p.index));
        }
        let lkey = profile
            .loops
            .iter()
            .find(|l| {
                l.segments.len() == segments.len()
                    && l.segments
                        .iter()
                        .all(|s| segments.iter().any(|t| t.key == s.key))
            })
            .map(|l| l.key)
            .unwrap_or_else(|| {
                LoopKey(
                    Name::derive(
                        key,
                        Role::Sweep(SweepRole::UnitedLoop),
                        &[Name::from_u128(segments[0].key.0)],
                    )
                    .to_u128(),
                )
            });
        let from = profile.loops[owner[pieces[kept[chain[0]].3].seg]].key;
        origins.insert(lkey, from);
        loops.push(Loop {
            key: lkey,
            segments,
        });
    }
    let profile = ValidProfile::new(Profile {
        frame: profile.frame,
        loops,
    })
    .map_err(|e| in_input_keys(e, &sources, &origins))?;
    Ok(United { profile, sources })
}

/// A refusal of the region's profile, by the keys the caller gave: its
/// pieces' `sources`, and the input loop each made loop starts from.
fn in_input_keys(
    e: Error,
    sources: &BTreeMap<SegmentKey, (SegmentKey, usize)>,
    origins: &BTreeMap<LoopKey, LoopKey>,
) -> Error {
    let back = |k: SegmentKey| sources.get(&k).map_or(k, |s| s.0);
    match e {
        Error::InvalidProfile(ProfileError::Touching { a, b }) => touching(back(a), back(b)),
        Error::InvalidProfile(ProfileError::NotClosed { after, .. }) => {
            touching(back(after), back(after))
        }
        Error::InvalidProfile(ProfileError::ShortSegment { segment }) => {
            touching(back(segment), back(segment))
        }
        Error::InvalidProfile(ProfileError::Degenerate { loop_ }) => {
            degenerate(origins.get(&loop_).copied().unwrap_or(loop_))
        }
        other => other,
    }
}

pub(super) fn touching(a: SegmentKey, b: SegmentKey) -> Error {
    Error::InvalidProfile(ProfileError::Touching { a, b })
}

pub(super) fn degenerate(l: LoopKey) -> Error {
    Error::InvalidProfile(ProfileError::Degenerate { loop_: l })
}

/// Two cuts, or a cut and an end, closer than this are one.
const CUT_GAP: f64 = 4.0 * LINEAR_RESOLUTION;

/// Segments `a` and `b` run together somewhere (their cuts hold where).
#[derive(Clone, Debug)]
pub(super) struct Overlap {
    pub(super) a: usize,
    pub(super) b: usize,
}

/// Every cut each segment takes, and every overlap.
pub(super) fn cuts_of(
    segs: &[&Segment],
    m: &Meter<'_>,
) -> Result<(Vec<Vec<f64>>, Vec<Overlap>), Error> {
    let chains: Vec<Chain2> = segs
        .iter()
        .map(|s| Chain2::new(&s.curve, s.t0, s.t1))
        .collect();
    for (i, c) in chains.iter().enumerate() {
        if c.free_form && !intersect2::chain_simple(c) {
            return Err(touching(segs[i].key, segs[i].key));
        }
    }
    let boxes: Vec<(Vector2, Vector2)> = chains.iter().map(|c| (c.lo, c.hi)).collect();
    let mut cuts = vec![Vec::new(); segs.len()];
    let mut overlaps = Vec::new();
    let pairs = intersect2::overlapping_pairs(&boxes);
    let found = m.par_map(&pairs, |m, &(i, j)| {
        let (a, b) = (segs[i], segs[j]);
        intersect2::crossings_in(
            (&a.curve, [a.t0, a.t1]),
            (&b.curve, [b.t0, b.t1]),
            LINEAR_RESOLUTION,
            m,
        )
    });
    for (&(i, j), meets) in pairs.iter().zip(found) {
        let meets = meets.ok_or_else(|| touching(segs[i].key, segs[j].key))?;
        for meet in meets {
            match meet {
                Meet2::Point { ta, tb, .. } => {
                    cuts[i].push(ta);
                    cuts[j].push(tb);
                }
                Meet2::Overlap { ta, tb } => {
                    cuts[i].extend(ta);
                    cuts[j].extend(tb);
                    overlaps.push(Overlap { a: i, b: j });
                }
            }
        }
    }
    Ok((cuts, overlaps))
}

/// A piece of an input segment: `seg` its index, `index` its place along
/// it from `t0`, `whole` when the segment wasn't cut.
#[derive(Clone, Debug)]
pub(super) struct Piece {
    pub(super) seg: usize,
    pub(super) index: usize,
    pub(super) whole: bool,
    pub(super) segment: Segment,
}

/// Every segment cut at its cuts, in input order, each piece its way.
pub(super) fn cut(segs: &[&Segment], cuts: &[Vec<f64>]) -> Vec<Piece> {
    let mut out = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        let (lo, hi) = (s.t0.min(s.t1), s.t0.max(s.t1));
        let mut ts: Vec<f64> = cuts[i]
            .iter()
            .copied()
            .filter(|&t| t > lo && t < hi)
            .collect();
        ts.sort_by(f64::total_cmp);
        if s.t1 < s.t0 {
            ts.reverse();
        }
        let mut bounds = vec![s.t0];
        for t in ts {
            let last = *bounds.last().expect("the start");
            if s.curve.point(last).distance(s.curve.point(t)) > CUT_GAP {
                bounds.push(t);
            }
        }
        if bounds.len() > 1
            && s.curve
                .point(*bounds.last().expect("a cut"))
                .distance(s.curve.point(s.t1))
                <= CUT_GAP
        {
            bounds.pop();
        }
        bounds.push(s.t1);
        let whole = bounds.len() == 2;
        for (k, w) in bounds.windows(2).enumerate() {
            out.push(Piece {
                seg: i,
                index: k,
                whole,
                segment: Segment {
                    key: s.key,
                    curve: s.curve.clone(),
                    t0: w[0],
                    t1: w[1],
                },
            });
        }
    }
    out
}

/// Each piece's start and end vertex.
pub(super) fn vertices(pieces: &[Piece]) -> Vec<[usize; 2]> {
    let pts: Vec<Point2> = pieces
        .iter()
        .flat_map(|p| [p.segment.start(), p.segment.end()])
        .collect();
    let mut parent: Vec<usize> = (0..pts.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut order: Vec<usize> = (0..pts.len()).collect();
    order.sort_by(|&a, &b| pts[a].x.total_cmp(&pts[b].x).then(a.cmp(&b)));
    for (k, &i) in order.iter().enumerate() {
        for &j in &order[k + 1..] {
            if pts[j].x - pts[i].x > CUT_GAP {
                break;
            }
            if pts[i].distance(pts[j]) <= CUT_GAP {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
    }
    (0..pieces.len())
        .map(|k| [root(&mut parent, 2 * k), root(&mut parent, 2 * k + 1)])
        .collect()
}

/// Pieces that are one stretch of curve, each group in input order; a
/// piece apart from every other is a group of one.
pub(super) fn stretches(
    pieces: &[Piece],
    ends: &[[usize; 2]],
    overlaps: &[Overlap],
) -> Vec<Vec<usize>> {
    let mut group: Vec<usize> = (0..pieces.len()).collect();
    let pairs: std::collections::BTreeSet<(usize, usize)> = overlaps
        .iter()
        .map(|o| (o.a.min(o.b), o.a.max(o.b)))
        .collect();
    let mid = |p: &Piece| p.segment.curve.point((p.segment.t0 + p.segment.t1) / 2.0);
    for i in 0..pieces.len() {
        for j in i + 1..pieces.len() {
            let (si, sj) = (pieces[i].seg, pieces[j].seg);
            if !pairs.contains(&(si.min(sj), si.max(sj))) {
                continue;
            }
            let (a, b) = (ends[i], ends[j]);
            let same = a == b || a == [b[1], b[0]];
            if same && mid(&pieces[i]).distance(mid(&pieces[j])) <= CUT_GAP {
                let g = group[i].min(group[j]);
                let (gi, gj) = (group[i], group[j]);
                for x in group.iter_mut() {
                    if *x == gi || *x == gj {
                        *x = g;
                    }
                }
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, g) in group.into_iter().enumerate() {
        out.entry(g).or_default().push(i);
    }
    out.into_values().collect()
}

/// The winding numbers left and right of piece `i` (of `group`), summed
/// over the input loops' chains. `candidates` are the pieces to keep the
/// probe clear of.
pub(super) fn sides(
    i: usize,
    pieces: &[Piece],
    group: &[usize],
    (loops, rings): (&[Vec<Chain2>], &[(Vector2, Vector2)]),
    candidates: &Boxes,
    m: &Meter<'_>,
) -> Option<(i64, i64)> {
    let s = &pieces[i].segment;
    let tm = (s.t0 + s.t1) / 2.0;
    let p = s.curve.point(tm);
    let mut t = s.curve.tangent(tm)?;
    if s.t1 < s.t0 {
        t = -t;
    }
    let n = Vector2::new(-t.y, t.x);
    // Across the stretch, the left side's winding is the right side's
    // plus each of the group's pieces' direction (+1 along piece `i`, -1
    // against it), so one side's winding gives the other's. Each half of
    // the probe is tried: between two crossings a sliver of a few
    // micrometres keeps the other curve within `CUT_GAP` of one side
    // (ryucad 55.B's "9 t" with tight tracking), never of both.
    let mut delta = 0;
    for &j in group {
        let q = &pieces[j].segment;
        let mut u = q.curve.tangent((q.t0 + q.t1) / 2.0)?;
        if q.t1 < q.t0 {
            u = -u;
        }
        delta += if u.dot(t) > 0.0 { 1 } else { -1 };
    }
    // A loop whose box, grown by the resolution, misses `q` winds about it
    // zero times: every piece's hull misses it, so `winding` would sum
    // its far-side angles to a whole number of zero turns.
    let wind = |q: Point2| -> Option<i64> {
        let v = q.to_vector();
        loops
            .iter()
            .zip(rings)
            .filter(|(_, b)| meets(**b, v, LINEAR_RESOLUTION))
            .map(|(c, _)| winding(v, c))
            .sum()
    };
    let mut d = reach(s, p).max(4.0 * CUT_GAP) / 4.0;
    while d >= CUT_GAP {
        let (l, r) = (p + n * d, p - n * d);
        if probe_clear(i, p, l, pieces, group, candidates, m) == Some(true) {
            let wl = wind(l)?;
            return Some((wl, wl - delta));
        }
        if probe_clear(i, p, r, pieces, group, candidates, m) == Some(true) {
            let wr = wind(r)?;
            return Some((wr + delta, wr));
        }
        d /= 2.0;
    }
    None
}

/// The pieces' boxes, ordered by their least `x`, so a probe's candidates
/// are found without a pass over every piece; candidates come in piece
/// order, as a pass over them all would meet them.
pub(super) struct Boxes {
    boxes: Vec<(Vector2, Vector2)>,
    by_x: Vec<usize>,
    widest: f64,
}

impl Boxes {
    pub(super) fn new(pieces: &[Piece]) -> Boxes {
        let boxes: Vec<(Vector2, Vector2)> = pieces
            .iter()
            .map(|p| {
                let c = Chain2::new(&p.segment.curve, p.segment.t0, p.segment.t1);
                (c.lo, c.hi)
            })
            .collect();
        let mut by_x: Vec<usize> = (0..boxes.len()).collect();
        by_x.sort_by(|&i, &j| boxes[i].0.x.total_cmp(&boxes[j].0.x).then(i.cmp(&j)));
        let widest = boxes.iter().map(|b| b.1.x - b.0.x).fold(0.0, f64::max);
        Boxes {
            boxes,
            by_x,
            widest,
        }
    }

    /// The pieces whose boxes meet `[lo, hi]`, in piece order.
    pub(super) fn meeting(&self, lo: Vector2, hi: Vector2) -> Vec<usize> {
        let from = self
            .by_x
            .partition_point(|&i| self.boxes[i].0.x < lo.x - self.widest);
        let mut out: Vec<usize> = self.by_x[from..]
            .iter()
            .copied()
            .take_while(|&i| self.boxes[i].0.x <= hi.x)
            .filter(|&i| {
                let (l, h) = self.boxes[i];
                !(h.x < lo.x || l.x > hi.x || h.y < lo.y || l.y > hi.y)
            })
            .collect();
        out.sort_unstable();
        out
    }
}

/// How far a piece reaches from its start: its chord, or, for a closed
/// piece (a whole circle) whose chord is zero, its middle `p`. A probe a
/// quarter of that long keeps its ends well off the curve, where windings
/// certify quickly; one only `CUT_GAP` long, near a whole circle of radius
/// 4, took 0.14 s to certify (10 s under ASan; the `unite` fuzz target).
fn reach(s: &Segment, p: Point2) -> f64 {
    s.start().distance(s.end()).max(s.start().distance(p))
}

/// Whether the probe from `a` to `b` meets piece `i` once and no piece
/// outside `group`; `None` when a meeting can't be certified.
fn probe_clear(
    i: usize,
    a: Point2,
    b: Point2,
    pieces: &[Piece],
    group: &[usize],
    candidates: &Boxes,
    m: &Meter<'_>,
) -> Option<bool> {
    let probe = Curve2::Line2(Line2::through(a, b).ok()?);
    let range = [0.0, a.distance(b)];
    let (lo, hi) = (
        Vector2::new(a.x.min(b.x), a.y.min(b.y)),
        Vector2::new(a.x.max(b.x), a.y.max(b.y)),
    );
    for j in candidates.meeting(lo, hi) {
        let s = &pieces[j].segment;
        if j != i && group.contains(&j) {
            continue;
        }
        let meets = intersect2::crossings_in(
            (&probe, range),
            (&s.curve, [s.t0, s.t1]),
            LINEAR_RESOLUTION,
            m,
        )?;
        let ok = if j == i {
            meets.len() == 1 && matches!(meets[0], Meet2::Point { .. })
        } else {
            meets.is_empty()
        };
        if !ok {
            return Some(false);
        }
    }
    Some(true)
}

/// The box of a loop's chains (the closing gaps between them lie within
/// it, since their ends do).
fn ring_box(chains: &[Chain2]) -> (Vector2, Vector2) {
    let inf = f64::INFINITY;
    chains.iter().fold(
        (Vector2::new(inf, inf), Vector2::new(-inf, -inf)),
        |(lo, hi), c| {
            (
                Vector2::new(lo.x.min(c.lo.x), lo.y.min(c.lo.y)),
                Vector2::new(hi.x.max(c.hi.x), hi.y.max(c.hi.y)),
            )
        },
    )
}

/// Whether `v` lies in the box grown by `g`.
fn meets((lo, hi): (Vector2, Vector2), v: Vector2, g: f64) -> bool {
    lo.x - g <= v.x && v.x <= hi.x + g && lo.y - g <= v.y && v.y <= hi.y + g
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Circle2, Frame2, Line2};

    pub(super) const K: OpKey = OpKey(0x5545);

    pub(super) fn poly(key: u128, pts: &[(f64, f64)]) -> Loop {
        let n = pts.len();
        Loop {
            key: LoopKey(key),
            segments: (0..n)
                .map(|i| {
                    let (a, b) = (pts[i], pts[(i + 1) % n]);
                    let (p, q) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
                    Segment {
                        key: SegmentKey(key * 100 + i as u128),
                        curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                        t0: 0.0,
                        t1: p.distance(q),
                    }
                })
                .collect(),
        }
    }

    pub(super) fn square(key: u128, x: f64, y: f64, s: f64, ccw: bool) -> Loop {
        let mut pts = vec![(x, y), (x + s, y), (x + s, y + s), (x, y + s)];
        if !ccw {
            pts.reverse();
        }
        poly(key, &pts)
    }

    pub(super) fn circle(key: u128, x: f64, y: f64, r: f64, ccw: bool) -> Loop {
        let f = Frame2::new(Point2::new(x, y), Vector2::new(1.0, 0.0), true).unwrap();
        let (t0, t1) = if ccw {
            (0.0, core::f64::consts::TAU)
        } else {
            (core::f64::consts::TAU, 0.0)
        };
        Loop {
            key: LoopKey(key),
            segments: vec![Segment {
                key: SegmentKey(key * 100),
                curve: Curve2::Circle2(Circle2::new(f, r).unwrap()),
                t0,
                t1,
            }],
        }
    }

    /// The region's area: each lump's outer loop less its holes.
    pub(super) fn area(p: &ValidProfile) -> f64 {
        p.lumps()
            .iter()
            .map(|l| l.outer.area + l.holes.iter().map(|h| h.area).sum::<f64>())
            .sum()
    }

    #[test]
    fn bad_input_is_refused_as_a_profile_is() {
        let e = unite_loops(K, Frame::WORLD, vec![]).unwrap_err();
        assert_eq!(e, Error::InvalidProfile(ProfileError::Empty));
        let mut open = square(1, 0.0, 0.0, 1.0, true);
        open.segments.pop();
        assert!(matches!(
            unite_loops(K, Frame::WORLD, vec![open]).unwrap_err(),
            Error::InvalidProfile(ProfileError::NotClosed { .. })
        ));
    }

    #[test]
    fn the_new_roles_have_codes_of_their_own() {
        // `name`'s `role_codes_are_distinct` checks their codes; here, the
        // names they derive and how they read.
        let n = |r| Name::derive(K, Role::Sweep(r), &[Name::from_u128(1)]);
        let (a, b) = (n(SweepRole::UnitedPiece), n(SweepRole::UnitedLoop));
        assert_ne!(a, b);
        assert_ne!(a, n(SweepRole::ChainEnd));
        assert_eq!(
            Role::Sweep(SweepRole::UnitedPiece).to_string(),
            "united-piece"
        );
        assert_eq!(
            Role::Sweep(SweepRole::UnitedLoop).to_string(),
            "united-loop"
        );
    }

    #[test]
    fn apart_loops_are_decided_by_nesting() {
        // A ring: a square with a square hole the other way round.
        let ring = vec![
            square(1, 0.0, 0.0, 4.0, true),
            square(2, 1.0, 1.0, 2.0, false),
        ];
        let u = unite_loops(K, Frame::WORLD, ring.clone()).unwrap();
        assert_eq!(
            u.profile,
            ValidProfile::new(Profile {
                frame: Frame::WORLD,
                loops: ring
            })
            .unwrap()
        );
        assert_eq!(area(&u.profile), 12.0);
        // The same way round: nonzero fills the inner square.
        let same = vec![
            square(1, 0.0, 0.0, 4.0, true),
            square(2, 1.0, 1.0, 2.0, true),
        ];
        let u = unite_loops(K, Frame::WORLD, same).unwrap();
        assert_eq!(u.profile.lumps().len(), 1);
        assert!(u.profile.lumps()[0].holes.is_empty());
        assert_eq!(area(&u.profile), 16.0);
        // An island in the hole of a ring, and loops that cancel.
        let island = vec![
            square(1, 0.0, 0.0, 6.0, true),
            square(2, 1.0, 1.0, 4.0, false),
            circle(3, 3.0, 3.0, 1.0, true),
        ];
        let u = unite_loops(K, Frame::WORLD, island).unwrap();
        assert_eq!(u.profile.lumps().len(), 2);
        assert_eq!(u.sources[&SegmentKey(300)], (SegmentKey(300), 0));
        let cancel = vec![
            square(1, 0.0, 0.0, 4.0, true),
            square(2, -1.0, -1.0, 6.0, false),
        ];
        assert!(
            unite_loops(K, Frame::WORLD, cancel).is_ok(),
            "a ring of the outer loop alone"
        );
    }

    #[test]
    fn crossing_squares_cut_each_other_twice() {
        let loops = [
            square(1, 0.0, 0.0, 2.0, true),
            square(2, 1.0, 1.0, 2.0, true),
        ];
        let segs: Vec<&Segment> = loops.iter().flat_map(|l| &l.segments).collect();
        // unmetered: a test's own small arrangement
        let (cuts, overlaps) = cuts_of(&segs, &Meter::free()).unwrap();
        assert!(overlaps.is_empty());
        let pieces = cut(&segs, &cuts);
        // Each square's right and top edges (or left and bottom) cross the
        // other once: 8 segments, 4 of them cut in two.
        assert_eq!(pieces.len(), 12);
        assert_eq!(pieces.iter().filter(|p| p.whole).count(), 4);
        for p in &pieces {
            let s = segs[p.seg];
            let (lo, hi) = (s.t0.min(s.t1), s.t0.max(s.t1));
            assert!(p.segment.t0 >= lo && p.segment.t1 <= hi);
        }
    }

    #[test]
    fn shared_edges_are_one_stretch() {
        // Two unit squares side by side, sharing the edge x = 1.
        let loops = [
            square(1, 0.0, 0.0, 1.0, true),
            square(2, 1.0, 0.0, 1.0, true),
        ];
        let segs: Vec<&Segment> = loops.iter().flat_map(|l| &l.segments).collect();
        // unmetered: a test's own small arrangement
        let (cuts, overlaps) = cuts_of(&segs, &Meter::free()).unwrap();
        assert_eq!(overlaps.len(), 1);
        let pieces = cut(&segs, &cuts);
        let ends = vertices(&pieces);
        let groups = stretches(&pieces, &ends, &overlaps);
        let shared: Vec<_> = groups.iter().filter(|g| g.len() == 2).collect();
        assert_eq!(shared.len(), 1);
        let distinct: std::collections::BTreeSet<_> = ends.iter().flatten().collect();
        assert_eq!(distinct.len(), 6, "the two squares' six corners");
    }

    #[test]
    fn sides_are_wound_about_as_the_loops_say() {
        let loops = [
            square(1, 0.0, 0.0, 2.0, true),
            square(2, 1.0, 1.0, 2.0, true),
        ];
        let chains: Vec<Vec<Chain2>> = loops
            .iter()
            .map(|l| {
                l.segments
                    .iter()
                    .map(|s| Chain2::new(&s.curve, s.t0, s.t1))
                    .collect()
            })
            .collect();
        let segs: Vec<&Segment> = loops.iter().flat_map(|l| &l.segments).collect();
        // unmetered: a test's own small arrangement
        let (cuts, _) = cuts_of(&segs, &Meter::free()).unwrap();
        let pieces = cut(&segs, &cuts);
        let all = Boxes::new(&pieces);
        let rings: Vec<(Vector2, Vector2)> = chains.iter().map(|c| ring_box(c)).collect();
        let mut seen = std::collections::BTreeSet::new();
        for (i, p) in pieces.iter().enumerate() {
            // unmetered: a test's own small arrangement
            let (l, r) = sides(i, &pieces, &[i], (&chains, &rings), &all, &Meter::free()).unwrap();
            seen.insert((l, r));
            // Counterclockwise loops: their inside is on the left.
            assert!(l >= r, "{:?}", p.segment);
        }
        // Outside edges (1 | 0), and the halves inside the other square (2 | 1).
        assert!(seen.contains(&(1, 0)) && seen.contains(&(2, 1)));
    }

    #[test]
    fn crossing_squares_unite_into_one_loop() {
        let loops = vec![
            square(1, 0.0, 0.0, 2.0, true),
            square(2, 1.0, 1.0, 2.0, true),
        ];
        let u = unite_loops(K, Frame::WORLD, loops).unwrap();
        assert_eq!(u.profile.lumps().len(), 1);
        assert!((area(&u.profile) - 7.0).abs() <= 1e-12);
        let outer = &u.profile.lumps()[0].outer;
        assert_eq!(outer.segments.len(), 8);
        // The edges no crossing touched keep their keys; cut ones don't.
        assert!(outer.segments.iter().any(|s| s.key == SegmentKey(100)));
        assert!(
            outer
                .segments
                .iter()
                .all(|s| u.sources.contains_key(&s.key))
        );
        let again = unite_loops(
            K,
            Frame::WORLD,
            vec![
                square(1, 0.0, 0.0, 2.0, true),
                square(2, 1.0, 1.0, 2.0, true),
            ],
        )
        .unwrap();
        assert_eq!(again, u, "the same bits and keys every time");
    }

    #[test]
    fn a_slash_through_a_ring_fills_where_it_crosses_the_hole() {
        // Ø: a ring (outer counterclockwise, inner clockwise) and a bar
        // across it, counterclockwise.
        let loops = vec![
            circle(1, 0.0, 0.0, 2.0, true),
            circle(2, 0.0, 0.0, 1.0, false),
            poly(3, &[(-2.5, -0.25), (2.5, -0.25), (2.5, 0.25), (-2.5, 0.25)]),
        ];
        let u = unite_loops(K, Frame::WORLD, loops).unwrap();
        // The ring is 3π; the bar (2.5 in all) adds what lies off the
        // ring: its ends and its part across the hole, which it cuts in two.
        assert_eq!(u.profile.lumps().len(), 1);
        assert_eq!(u.profile.lumps()[0].holes.len(), 2);
        let a = area(&u.profile);
        assert!(a > 3.0 * core::f64::consts::PI && a < 3.0 * core::f64::consts::PI + 2.5);
    }

    #[test]
    fn a_made_loop_that_is_refused_is_named_by_an_input_loop() {
        let made = LoopKey(77);
        let origins = BTreeMap::from([(made, LoopKey(2))]);
        let say = |l| in_input_keys(degenerate(l), &BTreeMap::new(), &origins);
        assert_eq!(say(made), degenerate(LoopKey(2)));
        // A loop the union left whole has its own key.
        assert_eq!(say(LoopKey(1)), degenerate(LoopKey(1)));
    }

    #[test]
    fn a_shared_edge_is_one_lump_and_a_corner_touch_is_refused() {
        let side = vec![
            square(1, 0.0, 0.0, 1.0, true),
            square(2, 1.0, 0.0, 1.0, true),
        ];
        let u = unite_loops(K, Frame::WORLD, side).unwrap();
        assert_eq!(u.profile.lumps().len(), 1);
        assert!((area(&u.profile) - 2.0).abs() <= 1e-12);
        let corner = vec![
            square(1, 0.0, 0.0, 1.0, true),
            square(2, 1.0, 1.0, 1.0, true),
        ];
        assert!(matches!(
            unite_loops(K, Frame::WORLD, corner).unwrap_err(),
            Error::InvalidProfile(ProfileError::Touching { .. })
        ));
    }

    #[test]
    fn a_whole_circles_sides_are_probed_well_off_it() {
        // The `unite` fuzz target's slow unit: a whole circle round two
        // small loops. Its one piece's chord is zero; its reach is its
        // diameter.
        let loops = vec![
            circle(1, 0.0, 0.0, 0.1, true),
            square(2, 0.0, 0.0, 1.0 / 64.0 + 0.1, true),
            circle(3, 0.0, 0.9375, 4.0 * 60.0 / 64.0 + 0.1, true),
        ];
        let whole = &loops[2].segments[0];
        let mid = whole.curve.point((whole.t0 + whole.t1) / 2.0);
        assert!((reach(whole, mid) - 2.0 * (4.0 * 60.0 / 64.0 + 0.1)).abs() < 1e-12);
        // Its time bar is `unite_glyphs::a_whole_circle_round_two_loops_unites_within_its_bar`,
        // in release (#2026): a wall clock in a debug unit test failed on
        // loaded runners.
        let u = unite_loops(K, Frame::WORLD, loops).unwrap();
        assert_eq!(u.profile.lumps().len(), 1);
    }
}
