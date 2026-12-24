//! Offsets and shells from bytes, for the `offset` fuzz target and for
//! replaying what it has found: a body (as [`crate::blend_bytes`] makes
//! it, or that body blended), a distance on a coarse grid of fractions of
//! its size either way, now and then a face at a distance of its own or
//! at zero, and an offset or a shell.

use crate::blend_bytes::{blend_case, body};
use crate::euler_script::Bytes;
use ryukei::blend::blend;
use ryukei::name::{Name, OpKey};
use ryukei::offset::{OffsetSpec, ShellSpec};
use ryukei::topo::Body;

/// What to do to the body.
pub enum Op {
    Offset(OffsetSpec),
    Shell(ShellSpec),
}

/// An offset or a shell to try.
pub struct OffsetCase {
    pub body: Body,
    pub op: Op,
}

/// The distances tried, as shares of a body's least side.
const GRID: [f64; 5] = [0.01, 0.03, 0.1, 0.2, 0.4];

/// Distances past most bodies' curvature (plan 17.A, #421): a blend's
/// radius, a spline's bump, a sweep's turn, and on to shrinking bodies
/// away.
const PAST: [f64; 3] = [0.3, 0.6, 1.2];

/// An offset or a shell from bytes, or `None` when they give no body.
pub fn offset_case(data: &[u8]) -> Option<OffsetCase> {
    case_with(data, &GRID)
}

/// Distances past a body's radius, as shares of it, for the bodies with
/// poles (design 1448, plan 29.B): near its centre and past it.
const POLE_PAST: [f64; 6] = [-0.9, -0.5, -0.2, 0.2, 0.6, 1.2];

/// [`offset_case`] at distances past most bodies' curvature, where faces
/// pass their focal surfaces whole or in part.
pub fn offset_case_past(data: &[u8]) -> Option<OffsetCase> {
    // Design 1448 (plan 29.B): spline domes, spheres and rimmed
    // cylinders, where the first byte's bit 2 is set.
    if data.first().is_some_and(|&b| b & 0b100 != 0) {
        let mut b = Bytes::new(&data[1..]);
        let r = [0.1, 0.2, 0.3, 0.5][b.pick(4)];
        let key = OpKey(0x29b0);
        let body = match b.pick(3) {
            0 => crate::domes::dome(key, r, true)?,
            1 => crate::domes::sphere(key, r, true)?,
            _ => crate::domes::rimmed_cylinder(key, r, 2.0 * r, r * 0.2, true)?,
        };
        let distance = r * POLE_PAST[b.pick(POLE_PAST.len())];
        return Some(OffsetCase {
            body,
            op: Op::Offset(OffsetSpec {
                distance,
                faces: Vec::new(),
            }),
        });
    }
    // Ryukei 31.D (#1720): prisms whose sides fold in part shrunk, the
    // elliptic prism or a seeded star, where the first byte's bit 3 is
    // set: at a fraction of the way from the first fold on.
    if data.first().is_some_and(|&b| b & 0b1000 != 0) {
        return offset_case_fold(&data[1..]);
    }
    let mut case = case_with(data, &PAST)?;
    // Design 1448: past their curvature, bodies whose edges are splines
    // too (their fills fold or are banded), where the first byte's bit 1
    // is set.
    if data.first().is_some_and(|&b| b & 0b10 != 0) {
        crate::nurbs::convert_body(&mut case.body).ok()?;
    }
    Some(case)
}

/// Fractions of the way on from a prism's first fold, as shares of its
/// least radius of convex curvature.
const FOLD_PAST: [f64; 5] = [0.05, 0.15, 0.3, 0.6, 1.0];

/// A prism whose side folds in part shrunk (ryukei 31.D): the elliptic
/// prism (`1 × 0.6`, first fold at 0.36) or the star of a seed byte,
/// 1 or 2 tall, shrunk past its first fold by a share of it.
pub fn offset_case_fold(data: &[u8]) -> Option<OffsetCase> {
    let mut b = Bytes::new(data);
    let key = OpKey(0x31d0);
    let h = [1.0, 2.0][b.pick(2)];
    let (body, first) = match b.pick(2) {
        0 => (crate::folds::elliptic_prism(key, 1.0, 0.6, h)?, 0.36),
        _ => {
            let seed = b.pick(256) as u64;
            let (body, _, first) = crate::folds::star_prism(key, seed, h)?;
            (body, first)
        }
    };
    if !first.is_finite() {
        return None;
    }
    let distance = -first * (1.0 + FOLD_PAST[b.pick(FOLD_PAST.len())]);
    Some(OffsetCase {
        body,
        op: Op::Offset(OffsetSpec {
            distance,
            faces: Vec::new(),
        }),
    })
}

fn case_with(data: &[u8], grid: &[f64]) -> Option<OffsetCase> {
    let (&how, rest) = data.split_first()?;
    let (body, rest) = if how % 2 == 1 {
        // A blended body: its fillets' and chamfers' faces offset too.
        let case = blend_case(rest)?;
        let b = blend(OpKey(0x0ff), &case.body, &case.blends).ok()?.0;
        (b, &[][..])
    } else {
        body(rest)?
    };
    let mut b = Bytes::new(rest);
    let size = {
        let bx = body
            .faces()
            .map(|f| ryukei::intersect::face_box(&body, f))
            .reduce(|a, c| a.union(&c))?;
        let d = bx.max() - bx.min();
        d.x.min(d.y).min(d.z).max(0.1)
    };
    let d = size * grid[b.pick(grid.len())];
    let mut faces: Vec<Name> = body
        .faces()
        .map(|f| body.face(f).expect("a face").name)
        .collect();
    faces.sort();
    let mut some = |b: &mut Bytes| faces.remove(b.pick(faces.len().max(1)).min(faces.len() - 1));
    let op = match b.pick(4) {
        0 => Op::Shell(ShellSpec {
            thickness: d,
            outward: b.pick(4) == 0,
            open: if b.pick(3) == 0 {
                Vec::new()
            } else {
                vec![some(&mut b)]
            },
            faces: Vec::new(),
        }),
        k => {
            let distance = if k == 1 { d } else { -d };
            let own = match b.pick(3) {
                0 => vec![(some(&mut b), 0.0)],
                1 => vec![(some(&mut b), distance * 0.5)],
                _ => Vec::new(),
            };
            Op::Offset(OffsetSpec {
                distance,
                faces: own,
            })
        }
    };
    Some(OffsetCase { body, op })
}

#[cfg(test)]
mod fold_tests {
    use super::*;

    /// One fixed input reaches the global offset through a fold: the
    /// elliptic prism, 1 tall, shrunk 30 % past its first fold (0.468),
    /// builds its inner parallel prism, the side two crossing pieces.
    #[test]
    fn a_fold_case_reaches_the_global_fold_path() {
        let case = offset_case_past(&[0b1000, 0, 0, 0, 0, 0, 2]).unwrap();
        let Op::Offset(spec) = &case.op else {
            panic!("an offset");
        };
        assert!((spec.distance + 0.468).abs() < 1e-12, "{}", spec.distance);
        let (o, _) = ryukei::offset::offset_body(OpKey(0x0f5), &case.body, spec).unwrap();
        assert_eq!(ryukei::check::check(&o), []);
        assert_eq!(o.counts().faces, 4);
    }
}
