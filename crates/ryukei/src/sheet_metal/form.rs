//! Pressing forms (ryucad 42.B): each [`FormSpec`]'s piece and cut
//! ([`tools`]); every cut subtracted at once, every piece united, as
//! flanges are. A footprint must lie inside one flange's side, clear of
//! every other form's, or over holes that lie wholly under an offset's
//! raised plate, which go up with it (#2639); the result must recognize
//! with the forms already in it and the new ones.

pub(crate) mod chain;
pub(crate) mod section;
pub(crate) mod tools;

#[cfg(test)]
mod tests;

use super::cells::Verdict;
use super::flange::plan::SHORTEST;
use super::recognize::read;
use super::slab::{self, Slab};
use super::{Form, FormShape, FormSpec, OpenSide, SheetModel, SheetOptions};
use crate::boolean::{BooleanOp, Tool, boolean};
use crate::geom::{Point3, Rigid, Vector3};
use crate::name::Derive;
use crate::name::{Event, Journal, Name, OpKey, Role, SheetMetalRole, ToolKey};
use crate::topo::Body;
use crate::{Error, SheetMetalError};
use std::collections::{BTreeMap, BTreeSet};

/// The key of a form's cut, derived from the form's own key: its sweep
/// and its `ToolKey` share it.
pub fn cut_key(form: Name) -> u128 {
    Name::derive(
        OpKey(form.to_u128()),
        Role::SheetMetal(SheetMetalRole::FormCut),
        &[],
    )
    .to_u128()
}

/// An extruded hole's pilot radius in the blank (design 1320, The flat
/// pattern's forms): the plate's edge at `ρ_b − (ba + straight)`, `ρ_b`
/// where its bend meets the plate, `ba` its quarter-turn bend's developed
/// length, `straight` its collar past the bend, built as `tools` builds
/// it (`up` the form's direction, `r` its inner radius). Not positive: the
/// pilot closes up.
pub fn pilot_radius(diameter: f64, height: f64, up: bool, t: f64, r: f64, ba: f64) -> f64 {
    let collar = 0.5 * diameter + if up { t } else { 0.0 };
    // The bend's drawn side: inside the turn up, outside it down.
    let drawn = if up { r } else { r + t };
    (collar + drawn) - ba - (height - drawn)
}

/// A form's piece, cut and reach (see [`tools::tools`]), keyed as
/// [`form`] keys them: for tests and for callers drawing a form's
/// footprint.
#[doc(hidden)]
pub fn form_tools(s: &FormSpec, t: f64) -> Result<(Body, Body, f64), Error> {
    tools::tools(OpKey(s.key.to_u128()), OpKey(cut_key(s.key)), s, t)
}

fn placed(tools: &[(ToolKey, Body)]) -> Vec<Tool<'_>> {
    tools
        .iter()
        .map(|(k, b)| Tool {
            key: *k,
            body: b,
            place: Rigid::IDENTITY,
        })
        .collect()
}

/// `x` with its faces' names carried through `journal`: a split face's
/// children, a merge's child; a deleted face dropped.
pub fn form_renamed(x: &Form, journal: &Journal) -> Form {
    let carry = |names: &[Name]| -> Vec<Name> {
        let mut set: BTreeSet<Name> = names.iter().copied().collect();
        for e in journal.events() {
            match e {
                Event::Split { parent, children } => {
                    if set.remove(parent) {
                        set.extend(children.iter().copied());
                    }
                }
                Event::Merged { parents, child } => {
                    if parents.iter().any(|p| set.remove(p)) {
                        set.insert(*child);
                    }
                }
                Event::Deleted(n) => {
                    set.remove(n);
                }
                _ => {}
            }
        }
        set.into_iter().collect()
    };
    Form {
        name: x.name,
        faces: carry(&x.faces),
        open: carry(&x.open),
    }
}

/// The forms `specs` made in `out`, read from `journal` (the union's,
/// or [`form`]'s whole one), in `specs`' order: each one's faces those
/// its piece placed; its open faces (ryucad 45.A) the faces a merge of
/// one of those made that lie square to its side (an end merged into the
/// plate's thickness wall). A face merged into a side (a lead into the
/// plate's top) is the plate's.
pub fn forms_made<'a>(
    out: &Body,
    journal: &Journal,
    specs: impl IntoIterator<Item = &'a FormSpec>,
) -> Vec<Form> {
    let mut owner: BTreeMap<Name, u128> = BTreeMap::new();
    for e in journal.events() {
        if let Event::Placed { tool, to, .. } = e {
            owner.insert(*to, tool.0);
        }
    }
    specs
        .into_iter()
        .map(|s| {
            let k = s.key.to_u128();
            let faces: BTreeSet<Name> = owner
                .iter()
                .filter(|(_, o)| **o == k)
                .map(|(n, _)| *n)
                .collect();
            let z = s.frame.z().get();
            let mut open = BTreeSet::new();
            for e in journal.events() {
                let Event::Merged { parents, child } = e else {
                    continue;
                };
                if !parents.iter().any(|p| faces.contains(p)) {
                    continue;
                }
                let wall = match out.by_name(*child) {
                    Some(crate::topo::EntityId::Face(f)) => super::shape::flat(out, f)
                        .is_some_and(|fl| fl.normal.get().dot(z).abs() <= 1e-9),
                    _ => false,
                };
                if wall {
                    open.insert(*child);
                }
            }
            Form {
                name: s.key,
                faces: faces.into_iter().collect(),
                open: open.into_iter().collect(),
            }
        })
        .collect()
}

/// Presses `specs` into `body`, a sheet-metal part with `forms` already
/// in it: see the module's documentation. Refusals are
/// `Error::InvalidSheetMetal` (sizes, `FormOffFlange`, `FormsMeet`,
/// `NotSheetAfter`) or the booleans' own.
pub fn form(
    key: OpKey,
    body: &Body,
    specs: &[FormSpec],
    options: &SheetOptions,
    forms: &[Form],
) -> Result<(Body, Journal), Error> {
    let model = read(body, options, forms)?.model;
    let t = model.thickness;
    let mut specs: Vec<&FormSpec> = specs.iter().collect();
    specs.sort_by_key(|s| s.key);
    // Each form's open walls, found before any tool is built, so an open
    // end off its wall is refused at once (ryucad 45.A).
    let sides = side_faces(&model);
    let open_walls = specs
        .iter()
        .map(|s| walls(body, &sides, s, model.tolerance))
        .collect::<Result<Vec<_>, Error>>()?;
    let mut cuts = Vec::with_capacity(specs.len());
    let mut pieces = Vec::with_capacity(specs.len());
    let mut reach = Vec::with_capacity(specs.len());
    for s in &specs {
        let k = s.key.to_u128();
        let (piece, cut, r) = tools::tools(OpKey(k), OpKey(cut_key(s.key)), s, t)?;
        reach.push(r);
        cuts.push((ToolKey(cut_key(s.key)), cut));
        pieces.push((ToolKey(k), piece));
    }
    meets(&specs, &reach, t)?;
    let holes = inside(key, body, &sides, &open_walls, &specs, &cuts, &model)?;
    let mut journal = Journal::new();
    let cut_op = OpKey(Name::derive(key, Role::SheetMetal(SheetMetalRole::FormCut), &[]).to_u128());
    let (base, j) = boolean(cut_op, BooleanOp::Subtract, body, &placed(&cuts))?;
    journal.append(j);
    let (out, j) = boolean(key, BooleanOp::Unite, &base, &placed(&pieces))?;
    let mut made = forms_made(&out, &j, specs.iter().copied());
    journal.append(j);
    // The holes under a raised plate, cut through it where they now lie:
    // what cutting them after the form would have made.
    let out = match holes.first() {
        None => out,
        Some(first) => {
            let tools: Vec<Tool<'_>> = holes
                .iter()
                .map(|h| Tool {
                    key: h.key,
                    body: &h.plug,
                    place: Rigid::translation(h.lift),
                })
                .collect();
            let hole_op = OpKey(form_hole(key, first.form));
            let (cut, j) =
                boolean(hole_op, BooleanOp::Subtract, &out, &tools).map_err(|_| first.refusal())?;
            made = made.iter().map(|x| form_renamed(x, &j)).collect();
            journal.append(j);
            cut
        }
    };
    let mut after: Vec<Form> = forms.iter().map(|x| form_renamed(x, &journal)).collect();
    after.extend(made);
    if let Err(fault) = read(&out, options, &after) {
        if let Some(h) = holes.first() {
            return Err(h.refusal());
        }
        return Err(SheetMetalError::NotSheetAfter {
            fault: Box::new(fault),
        }
        .into());
    }
    Ok((out, journal))
}

/// A form's footprint on its side, as a convex polygon in world space: a
/// dimple's or collar's rim circumscribed by 64 sides; a bridge's or
/// louvre's rectangle, `reach` along its length either way, across from
/// `lo` to `hi` (a cheek `t` on a closed side, a kerf on a lanced one).
fn footprint(s: &FormSpec, reach: f64, t: f64) -> Vec<Point3> {
    let f = s.frame;
    let (o, x, y) = (f.origin(), f.x().get(), f.y().get());
    let rect = |lo: f64, hi: f64| -> Vec<Point3> {
        [(-reach, lo), (reach, lo), (reach, hi), (-reach, hi)]
            .iter()
            .map(|&(a, b)| o + x * a + y * b)
            .collect()
    };
    match s.shape {
        FormShape::Dimple { .. } | FormShape::ExtrudedHole { .. } => {
            let n = 64;
            let r = reach / crate::math::cos(core::f64::consts::PI / n as f64);
            (0..n)
                .map(|k| {
                    let a = core::f64::consts::TAU * k as f64 / n as f64;
                    let (sn, cs) = crate::math::sin_cos(a);
                    o + x * (r * cs) + y * (r * sn)
                })
                .collect()
        }
        FormShape::Bead { .. } | FormShape::Offset { .. } | FormShape::FlangedCutout { .. } => {
            path_outline(s, reach, t).0
        }
        FormShape::LancedBridge {
            width, kerf, open, ..
        } => {
            let (lanced, closed) = (0.5 * width + kerf, 0.5 * width + t);
            match open {
                None => rect(-lanced, lanced),
                Some(OpenSide::Left) => rect(-closed, lanced),
                Some(OpenSide::Right) => rect(-lanced, closed),
            }
        }
        FormShape::Louvre {
            width,
            height,
            kerf,
            open,
            ..
        } => {
            let lead = (s.radius + t) + t;
            let (lo, hi) = (
                -(0.5 * width + lead),
                tools::louvre_end(width, height, kerf, t),
            );
            match open {
                OpenSide::Left => rect(lo, hi),
                OpenSide::Right => rect(-hi, -lo),
            }
        }
    }
}

/// A path or region form's footprint as a closed polyline in the world
/// (64 sides a turn, ryucad 42.D): a bead's path offset `reach` either
/// side, joined by half-circles about its ends; a loop's offset `reach`
/// outward. Empty where the chain can't be offset. With it, the indices
/// `k` of its sides (`pts[k]` to `pts[k + 1]`, the last closing to the
/// first) that lie on a wall the form runs out through (ryucad 45.A): a
/// bead's open end straight across, an offset's open stretch's line.
fn path_outline(s: &FormSpec, reach: f64, t: f64) -> (Vec<Point3>, Vec<usize>) {
    use crate::geom::{Point2, Vector2};
    let none = (Vec::new(), Vec::new());
    // A bead's square or ramp end after an arc runs on straight first.
    let s = &tools::bead_lead_out(s, t);
    let Some(fwd) = chain::forward(&s.chain) else {
        return none;
    };
    let s = &FormSpec {
        chain: fwd,
        ..s.clone()
    };
    let f = s.frame;
    let world = |p: Point2| f.to_world(p.x, p.y, 0.0);
    if s.chain.is_empty() {
        return none;
    }
    if let FormShape::Bead { ends, .. } = s.shape {
        let (Some(l), Some(r)) = (
            chain::offset(&s.chain, reach, 50),
            chain::offset(&s.chain, -reach, 60),
        ) else {
            return none;
        };
        // Half a turn clockwise about `c` from the side `n` points to.
        let cap = |c: Point2, n: Vector2| -> Vec<Point2> {
            let a0 = crate::math::atan2(n.y, n.x);
            (1..32)
                .map(|k| {
                    let (sn, cs) =
                        crate::math::sin_cos(a0 - core::f64::consts::PI * k as f64 / 32.0);
                    Point2::new(c.x + reach * cs, c.y + reach * sn)
                })
                .collect()
        };
        let (first, last) = (&s.chain[0], &s.chain[s.chain.len() - 1]);
        let (Some(t0), Some(t1)) = (
            chain::tangent(first, first.t0),
            chain::tangent(last, last.t1),
        ) else {
            return none;
        };
        let left = |t: Vector2| Vector2::new(-t.y, t.x);
        let mut open = Vec::new();
        let mut pts = chain::sample(&l);
        let mut right = chain::sample(&r);
        right.reverse();
        let (Some(&ls), Some(&le), Some(&rs), Some(&re)) =
            (pts.first(), pts.last(), right.last(), right.first())
        else {
            return none;
        };
        match ends[1] {
            // Straight across the end, on its wall.
            super::BeadEnd::Open => open.push(pts.len() - 1),
            super::BeadEnd::Round => pts.extend(cap(chain::ends(last).1, left(t1))),
            e => {
                // Square across at its reach (ryucad 45.B): the left
                // offset's end run on, then the right's.
                let d = tools::bead_end_reach(s, t, e, reach);
                pts.push(le + t1 * d);
                pts.push(re + t1 * d);
            }
        }
        pts.extend(right);
        match ends[0] {
            super::BeadEnd::Open => open.push(pts.len() - 1),
            super::BeadEnd::Round => pts.extend(cap(chain::ends(first).0, left(t0) * -1.0)),
            e => {
                let d = tools::bead_end_reach(s, t, e, reach);
                pts.push(rs + t0 * -d);
                pts.push(ls + t0 * -d);
            }
        }
        return (pts.into_iter().map(world).collect(), open);
    }
    let Some(lp) = chain::counterclockwise(&s.chain, 10) else {
        return none;
    };
    let open_at = match s.shape {
        FormShape::Offset { .. } => tools::open_in_loop(s, &lp).unwrap_or_default(),
        _ => Vec::new(),
    };
    let Some(outer) = tools::mixed(&lp, -reach, 0.0, &open_at, 40) else {
        return none;
    };
    let mut pts = chain::sample(&outer);
    if !open_at.is_empty() {
        // An open stretch kept at offset zero meets its neighbours' offsets
        // at a point the sampler can give twice, an ulp apart: one side.
        let near = |a: Point2, b: Point2| crate::math::hypot(a.x - b.x, a.y - b.y) <= 1e-12;
        pts.dedup_by(|b, a| near(*a, *b));
        while pts.len() > 1 && near(pts[0], pts[pts.len() - 1]) {
            pts.pop();
        }
    }
    // The sides lying along an open stretch's line.
    let on = |p: Point2, i: usize| {
        let (a, b) = chain::ends(&lp[i]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        ((p.x - a.x) * dy - (p.y - a.y) * dx).abs() <= 1e-12 * crate::math::hypot(dx, dy)
    };
    let n = pts.len();
    let open = (0..n)
        .filter(|&k| {
            open_at
                .iter()
                .any(|&i| on(pts[k], i) && on(pts[(k + 1) % n], i))
        })
        .collect();
    (pts.into_iter().map(world).collect(), open)
}

/// A region form's loop moved `outward` (inward when negative), sampled
/// 64 sides a turn, in the world (ryucad 42.D: a flanged cut-out's
/// pilot); `None` where it can't be offset so far.
pub fn form_loop(s: &FormSpec, outward: f64) -> Option<Vec<Point3>> {
    let f = s.frame;
    let lp = chain::counterclockwise(&chain::forward(&s.chain)?, 10)?;
    let moved = chain::offset(&lp, -outward, 40)?;
    Some(
        chain::sample(&moved)
            .into_iter()
            .map(|p| f.to_world(p.x, p.y, 0.0))
            .collect(),
    )
}

/// How far a form's footprint reaches from its path, loop or centre on
/// its side. A path or region form's reach is a closed form of its
/// sizes, so its outline needs no sweep (a bead's takes a minute in a
/// debug build).
fn outline_reach(s: &FormSpec, t: f64) -> Result<f64, Error> {
    Ok(match s.shape {
        FormShape::Bead {
            width,
            depth,
            profile,
            ..
        } => match profile {
            super::BeadProfile::Round => {
                chain::round_drawn(width, depth, t, s.radius, s.up, false)
                    .ok_or(Error::Degenerate)?
                    .1
            }
            super::BeadProfile::Flat => tools::flat_bead_half(width, s.radius, t),
        },
        FormShape::Offset { run, .. } => run + ((s.radius + t) + t),
        FormShape::FlangedCutout { .. } => {
            let collar = if s.up { t } else { 0.0 };
            collar + if s.up { s.radius } else { s.radius + t } + t
        }
        _ => form_tools(s, t)?.2,
    })
}

/// The distances past each end of a bead's path at which its end's
/// level bend axes cross the path's line (ryucad 45.B), for fitting a
/// form with no vertical axis there: a square end's half section's arc
/// centres; a ramp's floor bend at `-r tan(φ/2)` and its mouth bend at
/// `run + (r + t) tan(φ/2)`, standing up or down. None for a round or
/// open end. Measured past a [`bead_lead_outs`] end's lead-out.
pub fn bead_end_axes(s: &FormSpec, t: f64) -> Result<[Vec<f64>; 2], Error> {
    let FormShape::Bead { depth, ends, .. } = s.shape else {
        return Ok([Vec::new(), Vec::new()]);
    };
    let sign = if s.up { 1.0 } else { -1.0 };
    let (_, half, _) = tools::bead_sections(s, t, sign)?;
    let centres: Vec<f64> = half
        .iter()
        .filter_map(|g| match &g.curve {
            crate::geom::Curve2::Circle2(c) => Some(c.frame().origin().x.abs()),
            _ => None,
        })
        .collect();
    let lead = tools::lead_outs(s, t);
    Ok([0, 1].map(|k| {
        let past: Vec<f64> = match ends[k] {
            super::BeadEnd::Square => centres.clone(),
            super::BeadEnd::Ramp { run } => {
                let h = crate::math::tan(0.5 * crate::math::atan2(depth, run));
                vec![-s.radius * h, run + (s.radius + t) * h]
            }
            _ => Vec::new(),
        };
        let on = lead[k].unwrap_or(0.0);
        past.into_iter().map(|d| d + on).collect()
    }))
}

/// The straight lead-out at each end of a bead's path, start and end of
/// its forward chain (#1715): where a square or ramp end follows an arc,
/// the path runs on along the arc's tangent before the end, a sheet's
/// thickness before a square end and a ramp's back besides. None at
/// every other end and for every other form. ryucad warns
/// `bead_end_led_out` with each.
pub fn bead_lead_outs(s: &FormSpec, t: f64) -> [Option<f64>; 2] {
    tools::lead_outs(s, t)
}

/// A form's footprint on its side as a closed polygon in the world, and
/// the indices of its sides that lie on a wall it runs out through
/// (ryucad 45.A; empty for a closed form): ryucad's marks draw every
/// other side.
pub fn form_footprint(s: &FormSpec, t: f64) -> Result<(Vec<Point3>, Vec<usize>), Error> {
    let reach = outline_reach(s, t)?;
    Ok(match s.shape {
        FormShape::Bead { .. } | FormShape::Offset { .. } | FormShape::FlangedCutout { .. } => {
            path_outline(s, reach, t)
        }
        _ => (footprint(s, reach, t), Vec::new()),
    })
}

/// A form's footprint on its side as a closed polygon in the world: a
/// point form's convex one, a path or region form's outline (ryucad
/// 42.D), for ryucad's marks.
pub fn form_outline(s: &FormSpec, t: f64) -> Result<Vec<Point3>, Error> {
    Ok(form_footprint(s, t)?.0)
}

/// The least distance between two segments in the plane.
fn seg_seg(a: [(f64, f64); 2], b: [(f64, f64); 2]) -> f64 {
    let d = |p: (f64, f64), s: [(f64, f64); 2]| {
        let (dx, dy) = (s[1].0 - s[0].0, s[1].1 - s[0].1);
        let l2 = dx * dx + dy * dy;
        let u = if l2 == 0.0 {
            0.0
        } else {
            (((p.0 - s[0].0) * dx + (p.1 - s[0].1) * dy) / l2).clamp(0.0, 1.0)
        };
        crate::math::hypot(p.0 - s[0].0 - u * dx, p.1 - s[0].1 - u * dy)
    };
    let cross = |o: (f64, f64), p: (f64, f64), q: (f64, f64)| {
        (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0)
    };
    if cross(b[0], b[1], a[0]) * cross(b[0], b[1], a[1]) < 0.0
        && cross(a[0], a[1], b[0]) * cross(a[0], a[1], b[1]) < 0.0
    {
        return 0.0;
    }
    d(a[0], b).min(d(a[1], b)).min(d(b[0], a)).min(d(b[1], a))
}

/// Whether `p` lies inside the closed polygon `poly` (even-odd).
fn within(p: (f64, f64), poly: &[(f64, f64)]) -> bool {
    let mut odd = false;
    for k in 0..poly.len() {
        let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            odd = !odd;
        }
    }
    odd
}

/// Whether two closed polygons, either not convex, are at least
/// `SHORTEST` apart: no side of one within it of a side of the other,
/// and neither inside the other.
fn apart_outlines(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    if a.is_empty() || b.is_empty() {
        return true;
    }
    let sides = |p: &[(f64, f64)]| {
        (0..p.len())
            .map(|k| [p[k], p[(k + 1) % p.len()]])
            .collect::<Vec<_>>()
    };
    let (sa, sb) = (sides(a), sides(b));
    let near = sa
        .iter()
        .any(|x| sb.iter().any(|y| seg_seg(*x, *y) < SHORTEST));
    !near && !within(a[0], b) && !within(b[0], a)
}

/// Refuses two forms whose footprints overlap or come within
/// `SHORTEST`: separating axes over both polygons' sides, in the first
/// one's plane. Forms on different planes are left to the booleans.
fn meets(specs: &[&FormSpec], reach: &[f64], t: f64) -> Result<(), Error> {
    let polys: Vec<Vec<Point3>> = specs
        .iter()
        .zip(reach)
        .map(|(s, &r)| footprint(s, r, t))
        .collect();
    for i in 0..specs.len() {
        for j in i + 1..specs.len() {
            let (a, b) = (specs[i].frame, specs[j].frame);
            let same = a.z().get().dot(b.z().get()).abs() >= 1.0 - 1e-12
                && (b.origin() - a.origin()).dot(a.z().get()).abs() <= SHORTEST;
            if !same {
                continue;
            }
            let flat = |p: &Point3| {
                let v = *p - a.origin();
                (v.dot(a.x().get()), v.dot(a.y().get()))
            };
            let (pa, pb): (Vec<_>, Vec<_>) = (
                polys[i].iter().map(flat).collect(),
                polys[j].iter().map(flat).collect(),
            );
            let points = specs[i].chain.is_empty() && specs[j].chain.is_empty();
            let clear = if points {
                apart(&pa, &pb)
            } else {
                apart_outlines(&pa, &pb)
            };
            if !clear {
                let mut names = [specs[i].key, specs[j].key];
                names.sort();
                return Err(SheetMetalError::FormsMeet { forms: names }.into());
            }
        }
    }
    Ok(())
}

/// Whether two convex polygons are at least `SHORTEST` apart along some
/// side's normal.
fn apart(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    let sides = |p: &[(f64, f64)]| {
        (0..p.len())
            .map(|k| {
                let (u, v) = (p[k], p[(k + 1) % p.len()]);
                (v.1 - u.1, u.0 - v.0)
            })
            .collect::<Vec<_>>()
    };
    sides(a).into_iter().chain(sides(b)).any(|(nx, ny)| {
        let l = crate::math::hypot(nx, ny);
        if l == 0.0 {
            return false;
        }
        let span = |p: &[(f64, f64)]| {
            p.iter()
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], q| {
                    let d = (q.0 * nx + q.1 * ny) / l;
                    [lo.min(d), hi.max(d)]
                })
        };
        let (sa, sb) = (span(a), span(b));
        sa[0].max(sb[0]) - sa[1].min(sb[1]) >= SHORTEST
    })
}

/// Every flange side's faces.
fn side_faces(model: &SheetModel) -> BTreeSet<Name> {
    model
        .flanges
        .iter()
        .flat_map(|f| f.sides.iter().flat_map(|s| s.faces.iter().copied()))
        .collect()
}

/// The holes already in the sheet under one form's raised plate (#2639).
struct Holes {
    form: Name,
    key: ToolKey,
    /// What the holes are missing of the sheet, and how far the plate
    /// lifts it.
    plug: Body,
    lift: Vector3,
    /// A wall of theirs, for a refusal.
    wall: Name,
}

impl Holes {
    fn refusal(&self) -> Error {
        off_flange(self.form, self.wall)
    }
}

fn off_flange(form: Name, face: Name) -> Error {
    SheetMetalError::FormOffFlange { form, face }.into()
}

/// The key, under `op`, of the holes `form` takes with it.
fn form_hole(op: OpKey, form: Name) -> u128 {
    let role = Role::SheetMetal(SheetMetalRole::FormCut);
    Name::derive(op, role, &[form]).to_u128()
}

/// Refuses a footprint that reaches anything of `body` but its flanges'
/// sides, the walls it runs out through (`open_walls`, ryucad 45.A) and
/// the holes wholly under its raised plate, which it gives.
fn inside(
    key: OpKey,
    body: &Body,
    sides: &BTreeSet<Name>,
    open_walls: &[BTreeSet<Name>],
    specs: &[&FormSpec],
    cuts: &[(ToolKey, Body)],
    model: &SheetModel,
) -> Result<Vec<Holes>, Error> {
    let mut out = Vec::new();
    for ((s, cut), walls) in specs.iter().zip(cuts).zip(open_walls) {
        let met = reached(key, body, sides, walls, cut)?;
        if !met.is_empty() {
            let holes = holes(key, body, sides, walls, s, cut, &met, model);
            out.push(holes.map_err(|wall| off_flange(s.key, wall))?);
        }
    }
    Ok(out)
}

/// The holes of `body` that `s`'s footprint `cut` covers, reaching their
/// walls `met`, where all it covers but the sheet's sides certainly lies
/// under its raised plate; else a wall that doesn't, or where a boolean
/// can't say, or `s` has no plate, the first. The plate is the sheet there
/// moved straight up or down, so its holes keep their shape; round it the
/// sheet is bent.
#[allow(clippy::too_many_arguments)]
fn holes(
    key: OpKey,
    body: &Body,
    sides: &BTreeSet<Name>,
    walls: &BTreeSet<Name>,
    s: &FormSpec,
    cut: &(ToolKey, Body),
    met: &[Name],
    model: &SheetModel,
) -> Result<Holes, Name> {
    let first = met[0];
    let t = model.thickness;
    // Each is a wall within the sheet: an earlier form's stands out of it.
    let within = Slab {
        origin: s.frame.origin(),
        up: -s.frame.z(),
        thickness: t,
    };
    let sound = |n: &Name| {
        let Some(crate::topo::EntityId::Face(f)) = body.by_name(*n) else {
            return false;
        };
        !model.forms.iter().any(|x| x.faces.contains(n))
            && slab::face_within(body, f, &within, model.tolerance) == Verdict::Yes
    };
    if let Some(n) = met.iter().find(|n| !sound(n)) {
        return Err(*n);
    }
    let hole = form_hole(OpKey(s.key.to_u128()), s.key);
    let less = |a: &Body, k: u128, b: &Body| {
        let tool = Tool {
            key: ToolKey(k),
            body: b,
            place: Rigid::IDENTITY,
        };
        let cut = boolean(OpKey(hole), BooleanOp::Subtract, a, &[tool]);
        cut.map(|(b, _)| b).map_err(|_| first)
    };
    let plate = |past: f64| match tools::plate(OpKey(hole), s, t, past) {
        Ok(Some(p)) => Ok(p),
        _ => Err(first),
    };
    // The plate's place in the sheet, reaching past both its sides.
    let (tall, _) = plate(2.0 * t)?;
    let round = (cut.0, less(&cut.1, 1, &tall)?);
    match reached(key, body, sides, walls, &round) {
        Ok(out) if out.is_empty() => {}
        Ok(out) => return Err(out[0]),
        Err(_) => return Err(first),
    }
    let (flush, lift) = plate(0.0)?;
    let plug = less(&flush, 2, body)?;
    if plug.faces().next().is_none() {
        return Err(first);
    }
    Ok(Holes {
        form: s.key,
        key: ToolKey(hole),
        plug,
        lift,
        wall: first,
    })
}

/// The faces of `body` that `cut` reaches, its flanges' `sides` and `walls`
/// apart: `cut` intersected with the body may keep, of the body's own
/// faces, only those (or pieces split from them).
fn reached(
    key: OpKey,
    body: &Body,
    sides: &BTreeSet<Name>,
    walls: &BTreeSet<Name>,
    (k, cut): &(ToolKey, Body),
) -> Result<Vec<Name>, Error> {
    let tool = [Tool {
        key: *k,
        body: cut,
        place: Rigid::IDENTITY,
    }];
    let (common, j) = boolean(key, BooleanOp::Intersect, body, &tool)?;
    let mut parent: BTreeMap<Name, Name> = BTreeMap::new();
    let mut from_tool = BTreeSet::new();
    for e in j.events() {
        match e {
            Event::Placed { to, .. } => {
                from_tool.insert(*to);
            }
            Event::Split {
                parent: p,
                children,
            } => {
                for c in children {
                    parent.insert(*c, *p);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for f in common.faces() {
        let n = common.faces[f].name;
        if from_tool.contains(&n) {
            continue;
        }
        let mut root = n;
        while let Some(&p) = parent.get(&root) {
            root = p;
        }
        if !sides.contains(&root) && !walls.contains(&root) {
            out.push(root);
        }
    }
    Ok(out)
}

/// The thickness walls `s` runs out through (ryucad 45.A): for each open
/// end, the planar face of `body` (not a side) whose plane holds its
/// point within `tol` and whose outward normal is its outward direction
/// within the angular resolution, the path meeting it square. None such:
/// `FormOffFlange`, naming the planar face square to the sides nearest
/// the end (the least name among equals).
fn walls(
    body: &Body,
    sides: &BTreeSet<Name>,
    s: &FormSpec,
    tol: f64,
) -> Result<BTreeSet<Name>, Error> {
    let ends = tools::open_ends(s)?;
    let mut out = BTreeSet::new();
    let z = s.frame.z().get();
    for end in ends {
        let mut found = None;
        let mut nearest: Option<(f64, Name)> = None;
        for f in body.faces() {
            let n = body.faces[f].name;
            if sides.contains(&n) {
                continue;
            }
            let Some(fl) = super::shape::flat(body, f) else {
                continue;
            };
            let normal = fl.normal.get();
            if normal.dot(z).abs() > 1e-9 {
                continue;
            }
            let h = fl.height(end.at).abs();
            if nearest.is_none_or(|(d, m)| (h, n) < (d, m)) {
                nearest = Some((h, n));
            }
            let eps = tol + super::shape::face_tolerance(body, f);
            let parallel = normal.cross(end.out).length() <= crate::tol::ANGULAR_RESOLUTION
                && normal.dot(end.out) > 0.0;
            if h <= eps && parallel && end.square {
                found = Some(n);
                break;
            }
        }
        match found {
            Some(n) => {
                out.insert(n);
            }
            None => {
                return Err(SheetMetalError::FormOffFlange {
                    form: s.key,
                    face: nearest.map_or(s.key, |(_, n)| n),
                }
                .into());
            }
        }
    }
    Ok(out)
}

/// Which of a form's closed bead ends, or its offset's lines not yet
/// open, lie on a flange's thickness wall square to the path (ryucad
/// 45.A): what a `form_off_flange` refusal's hint offers to open.
/// `stretches` index the spec's `chain`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CouldOpen {
    pub ends: [bool; 2],
    pub stretches: Vec<usize>,
}

/// [`CouldOpen`] for `s` pressed into `body` (with `forms` in it): each
/// closed end, or each line, tried open alone against the walls `form`
/// would find. Nothing is built.
pub fn could_open(
    body: &Body,
    s: &FormSpec,
    options: &SheetOptions,
    forms: &[Form],
) -> Result<CouldOpen, Error> {
    let model = read(body, options, forms)?.model;
    let sides = side_faces(&model);
    let tol = model.tolerance;
    let ok = |t: &FormSpec| walls(body, &sides, t, tol).is_ok();
    let mut out = CouldOpen::default();
    match s.shape {
        FormShape::Bead {
            width,
            depth,
            profile,
            ends,
        } => {
            for k in 0..2 {
                if ends[k] == super::BeadEnd::Open {
                    continue;
                }
                let mut alone = [super::BeadEnd::Round; 2];
                alone[k] = super::BeadEnd::Open;
                out.ends[k] = ok(&FormSpec {
                    shape: FormShape::Bead {
                        width,
                        depth,
                        profile,
                        ends: alone,
                    },
                    ..s.clone()
                });
            }
        }
        FormShape::Offset { .. } => {
            for (i, g) in s.chain.iter().enumerate() {
                if s.open.contains(&i) || !matches!(g.curve, crate::geom::Curve2::Line2(_)) {
                    continue;
                }
                if ok(&FormSpec {
                    open: vec![i],
                    ..s.clone()
                }) {
                    out.stretches.push(i);
                }
            }
        }
        _ => {}
    }
    Ok(out)
}
