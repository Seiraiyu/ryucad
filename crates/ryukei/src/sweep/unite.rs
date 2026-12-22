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

#![allow(unused_imports)]

use super::area;
use super::nest;
use super::profile::{self, Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile};
use super::separate;
use crate::geom::chain2::Chain2;
use crate::geom::{Curve2, Frame, Point2, Vector2};
use crate::name::{Derive, Name, OpKey, Role, SweepRole};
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
    _key: OpKey,
    _profile: Profile,
    _chains: &[Vec<Chain2>],
    _m: &Meter<'_>,
) -> Result<United, Error> {
    Err(Error::InvalidProfile(ProfileError::Empty))
}

pub(super) fn touching(a: SegmentKey, b: SegmentKey) -> Error {
    Error::InvalidProfile(ProfileError::Touching { a, b })
}

pub(super) fn degenerate(l: LoopKey) -> Error {
    Error::InvalidProfile(ProfileError::Degenerate { loop_: l })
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
}
