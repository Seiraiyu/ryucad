//! Patterns to ryukei tools. A pattern applies its seeds' own bodies
//! again (each a join's, a cut's or a hole's, from the seed's result),
//! moved for each instance: along one or two directions, turned about an
//! axis, or reflected in a plane. Every instance of every seed goes into
//! one kernel call per target.
//!
//! An instance's tool key is SipHash of
//! `ryucad.tool\0<part>\0<pattern>\0<seed>[\0<point>]\0<i>[\0<j>]`: a
//! hole seed's point, and the second index only past the first row, so
//! adding a second direction renames nothing of the first, and skipping
//! an instance or changing a spacing, angle or count renames nothing that
//! remains.

pub mod fill;

use crate::doc::files::Feature;
use crate::doc::geometry::GeomRef;
use crate::doc::id::Id;
use crate::doc::pattern::{Direction, Instance, Kind, MirrorPlane, Pattern};
use crate::doc::project::Part;
use crate::doc::solid::Operation;
use crate::error::{Code, Error, Result};
use crate::geometry::{At, Geom, Want, one, resolve};
use crate::rebuild::{Applied, Results};
use core::f64::consts::TAU;
use ryukei::geom::{Frame, Plane, Point3, Rigid, UnitVector3, Vector3};
use ryukei::name::{OpKey, ToolKey};

/// The tool key of an instance of a seed's tool (a hole seed's at
/// `point`).
pub fn instance_key(
    part: &Id,
    pattern: &Id,
    seed: &Id,
    point: Option<&Id>,
    [i, j]: Instance,
) -> ToolKey {
    let mut bytes = b"ryucad.tool\0".to_vec();
    let mut piece = |s: &str| {
        bytes.extend_from_slice(s.as_bytes());
        bytes.push(0);
    };
    piece(part.as_str());
    piece(pattern.as_str());
    piece(seed.as_str());
    if let Some(p) = point {
        piece(p.as_str());
    }
    piece(&i.to_string());
    // The same as `j > 0` for every index an unsigned pattern had.
    if j != 0 {
        piece(&j.to_string());
    }
    bytes.pop();
    ToolKey(OpKey::from_bytes(&bytes).0)
}

/// How an instance is placed: moved rigidly, or reflected in a plane.
#[derive(Clone, Debug)]
pub enum Motion {
    Rigid(Rigid),
    Mirror(Plane),
}

/// The operation a pattern's seeds share, judged from their files: each
/// must be a join or a cut (a hole is a cut), all alike, acting on the
/// pattern's targets.
pub fn check_seeds(part: &Part, id: &Id, p: &Pattern) -> Result<Operation> {
    let mut op: Option<Operation> = None;
    let (mut forms, mut others) = (false, false);
    for (k, seed) in p.features.iter().enumerate() {
        let at = format!("/features/{k}");
        let f = match part.features.get(seed) {
            Some(Ok(f)) => f,
            // Its file's fault, or its absence, is the order check's.
            _ => continue,
        };
        // Forms (ryucad 42.B) repeat linearly or circularly, never with
        // anything else.
        if let Feature::Form(_) = f {
            forms = true;
            if !matches!(p.kind, Kind::Linear { .. } | Kind::Circular { .. }) || others {
                let why = if others {
                    "its seeds mix forms with joins, cuts or holes; give the forms their own pattern"
                } else {
                    "a pattern repeats forms linearly or circularly; mirror the solid instead"
                };
                return Err(
                    Error::new(Code::InvalidParam, format!("pattern {id}: {why}"))
                        .with("feature", id)
                        .with("seed", seed)
                        .with("pointer", at),
                );
            }
            let theirs = f.targets();
            let same =
                theirs.len() == p.targets.len() && theirs.iter().all(|t| p.targets.contains(t));
            if !same {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "pattern {id} acts on {}, but its seed {seed} on {}: a pattern acts on its seeds' targets",
                        join(p.targets.iter()),
                        join(theirs.into_iter())
                    ),
                )
                .with("feature", id)
                .with("seed", seed)
                .with("pointer", "/targets"));
            }
            op = Some(Operation::Join);
            continue;
        }
        others = true;
        if forms {
            return Err(Error::new(
                Code::InvalidParam,
                format!("pattern {id}: its seeds mix forms with joins, cuts or holes; give the forms their own pattern"),
            )
            .with("feature", id)
            .with("seed", seed)
            .with("pointer", at));
        }
        // A fill's lattice is of hole places (ryucad 28.C).
        if matches!(p.kind, Kind::Fill { .. }) && !matches!(f, Feature::Hole(_)) {
            return Err(Error::new(
                Code::ReferenceWrongKind,
                format!(
                    "pattern {id}: its seed {seed} is a {}; a fill repeats holes",
                    f.type_name()
                ),
            )
            .with("feature", id)
            .with("seed", seed)
            .with("pointer", at));
        }
        let whole = match f {
            Feature::Mirror(_) => Some("a mirror, which copies a whole solid"),
            Feature::Thicken(_) => {
                Some("a thicken, which consumes a sheet or reads faces of one body")
            }
            _ => None,
        };
        if let Some(what) = whole {
            return Err(Error::new(
                Code::ReferenceWrongKind,
                format!("pattern {id}: its seed {seed} is {what}; a pattern repeats joins, cuts and holes"),
            )
            .with("feature", id)
            .with("seed", seed)
            .with("pointer", at));
        }
        let own = match f {
            Feature::Hole(_) => Some(Operation::Cut),
            f => f.combine().map(|c| c.operation),
        };
        let Some(own) = own.filter(|o| matches!(o, Operation::Join | Operation::Cut)) else {
            return Err(Error::new(
                Code::ReferenceWrongKind,
                format!(
                    "pattern {id}: its seed {seed} is a {} that joins or cuts nothing; a pattern repeats joins, cuts and holes",
                    f.type_name()
                ),
            )
            .with("feature", id)
            .with("seed", seed)
            .with("pointer", at));
        };
        if op.is_some_and(|o| o != own) {
            return Err(Error::new(
                Code::InvalidParam,
                format!("pattern {id}: its seeds join and cut; give each its own pattern"),
            )
            .with("feature", id)
            .with("seed", seed)
            .with("pointer", at));
        }
        op = Some(own);
        let theirs = f.targets();
        let same = theirs.len() == p.targets.len() && theirs.iter().all(|t| p.targets.contains(t));
        if !same {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "pattern {id} acts on {}, but its seed {seed} on {}: a pattern acts on its seeds' targets",
                    join(p.targets.iter()),
                    join(theirs.into_iter())
                ),
            )
            .with("feature", id)
            .with("seed", seed)
            .with("pointer", "/targets"));
        }
    }
    Ok(op.unwrap_or(Operation::Cut))
}

/// The seeds' own bodies as the pattern reads them, from their results,
/// with the operation they share ([`check_seeds`]).
pub fn seeds<'a>(
    part: &Part,
    id: &Id,
    p: &'a Pattern,
    before: &'a dyn Results,
) -> Result<(Operation, Vec<(&'a Id, &'a Applied)>)> {
    let op = check_seeds(part, id, p)?;
    let mut out: Vec<(&Id, &Applied)> = Vec::new();
    for seed in &p.features {
        let built = crate::graph::input(part, id, seed, before)?;
        // A hole all of whose places' axes missed applied nothing
        // (#816): there is nothing to repeat.
        let Some(applied) = built.applied() else {
            return Err(Error::new(
                Code::OperationNoEffect,
                format!(
                    "pattern {id}: seed {seed} applied nothing to repeat: every place's axis misses its targets"
                ),
            )
            .with("feature", id)
            .with("seed", seed));
        };
        out.push((seed, applied));
    }
    Ok((op, out))
}

fn join<'a>(ids: impl Iterator<Item = &'a Id>) -> String {
    ids.map(Id::as_str).collect::<Vec<_>>().join(", ")
}

/// Each instance with how it is placed, in [`Pattern::instances`] order.
pub fn motions(
    part: &Part,
    id: &Id,
    p: &Pattern,
    before: &dyn Results,
) -> Result<Vec<(Instance, Motion)>> {
    let instances = p.instances();
    match &p.kind {
        Kind::Linear { first, second } => {
            let step = |row: &crate::doc::pattern::Row, role: &str| -> Result<Vector3> {
                let d = direction(part, id, role, &row.direction, before)?;
                let s = row.spacing.meters();
                Ok(d * if row.reverse { -s } else { s })
            };
            let a = step(first, "direction")?;
            let b = match second {
                Some(r) => {
                    let b = step(r, "direction2")?;
                    let (ua, ub) = (a.normalize(), b.normalize());
                    if let (Some(ua), Some(ub)) = (ua, ub)
                        && ua.get().cross(ub.get()).length() <= ryukei::tol::ANGULAR_RESOLUTION
                    {
                        return Err(Error::new(
                            Code::InvalidParam,
                            format!("pattern {id}: its two directions are parallel"),
                        )
                        .with("feature", id)
                        .with("pointer", "/direction2"));
                    }
                    b
                }
                None => Vector3::ZERO,
            };
            Ok(instances
                .into_iter()
                .map(|[i, j]| {
                    let t = a * f64::from(i) + b * f64::from(j);
                    ([i, j], Motion::Rigid(Rigid::translation(t)))
                })
                .collect())
        }
        Kind::Circular { axis, count, angle } => {
            let (c, z) = axis_of(part, id, axis, before)?;
            let n = count.number();
            let a = angle.radians();
            let whole = a >= TAU - ryukei::tol::ANGULAR_RESOLUTION;
            let step = match (whole, n > 1.0) {
                (true, _) => TAU / n,
                (false, true) => a / (n - 1.0),
                (false, false) => 0.0,
            };
            let about = |t: f64| {
                Rigid::translation(c.to_vector())
                    .then_after(&Rigid::rotation(z, t))
                    .then_after(&Rigid::translation(-c.to_vector()))
            };
            Ok(instances
                .into_iter()
                .map(|[i, j]| ([i, j], Motion::Rigid(about(step * f64::from(i)))))
                .collect())
        }
        Kind::Mirror { plane } => {
            let plane = mirror_plane(part, id, plane, before)?;
            Ok(instances
                .into_iter()
                .map(|x| (x, Motion::Mirror(plane)))
                .collect())
        }
        Kind::Fill {
            face,
            direction,
            spacing,
            spacing2,
            margin,
        } => {
            let s1 = spacing.meters();
            let s2 = spacing2.as_ref().map_or(s1, crate::units::Quantity::meters);
            let m = margin.as_ref().map_or(0.0, crate::units::Quantity::meters);
            Ok(
                fill::lattice(part, id, p, face, direction.as_ref(), (s1, s2), m, before)?
                    .into_iter()
                    .map(|(i, r)| (i, Motion::Rigid(r)))
                    .collect(),
            )
        }
    }
}

/// Where a pattern's references resolve.
pub(crate) fn at<'a>(part: &'a Part, id: &'a Id, before: &'a dyn Results) -> At<'a> {
    At {
        part,
        order: part.order(),
        owner: id,
        results: before,
    }
}

/// A linear pattern's direction (`role`): any axis (an origin axis, a
/// straight edge from its start to its end, a datum axis, a sketch line),
/// or any plane's normal (a planar face's outward one, a datum plane's).
fn direction(
    part: &Part,
    id: &Id,
    role: &str,
    d: &Direction,
    before: &dyn Results,
) -> Result<Vector3> {
    if let GeomRef::Axis(a) = d {
        let [x, y, z] = a.vector();
        return Ok(Vector3::new(x, y, z));
    }
    let v = match resolve(&at(part, id, before), role, d, &[Want::Axis, Want::Plane])? {
        Geom::Axis(l) => l.to - l.origin,
        Geom::Plane(p) => p.normal,
        _ => unreachable!("asked for an axis or a plane"),
    };
    v.normalize().map(UnitVector3::get).ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            format!("pattern {id}: its {role} has no direction"),
        )
        .with("feature", id)
        .with("role", role)
    })
}

/// A circular pattern's axis: any axis (an origin axis through the
/// origin, a straight edge from its start to its end, a circular edge's
/// axis, a cylindrical, conical or toroidal face's, a datum axis, a
/// sketch line or circle).
fn axis_of(
    part: &Part,
    id: &Id,
    d: &Direction,
    before: &dyn Results,
) -> Result<(Point3, UnitVector3)> {
    let l = one(&at(part, id, before), "axis", d, Want::Axis)?.axis();
    Ok((l.origin, l.dir))
}

/// A mirror's plane: any plane (an origin plane through the origin, a
/// planar face's plane, a datum plane, a sketch's).
pub(crate) fn mirror_plane(
    part: &Part,
    id: &Id,
    m: &MirrorPlane,
    before: &dyn Results,
) -> Result<Plane> {
    let pl = one(&at(part, id, before), "plane", m, Want::Plane)?.plane();
    let (p, n) = (pl.point, pl.normal);
    let hint = if n.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let frame = Frame::new(p, n, hint).map_err(|e| {
        Error::new(Code::Internal, "a mirror plane that isn't one").with("kernel", format!("{e:?}"))
    })?;
    Ok(Plane::new(frame))
}

#[cfg(test)]
mod tests {
    use crate::doc::files::Feature;
    use crate::doc::id::Id;
    use crate::error::Code;
    use crate::rebuild::Built;
    use crate::session::Session;
    use crate::testing::call;
    use crate::units::Unit;
    use core::f64::consts::PI;
    use serde_json::{Value, json};
    use std::collections::BTreeSet;

    fn id(s: &str) -> Id {
        Id::parse(s, "feature").unwrap()
    }

    /// Writes feature `f` of type `ty` (its fields, in millimetres) last
    /// in part `p`, or where it already is.
    fn put(s: &mut Session, f: &str, ty: &str, fields: Value) {
        let mut v = fields;
        v["format"] = json!(3);
        v["kind"] = json!("ryucad.feature");
        v["type"] = json!(ty);
        let feature = Feature::from_json(&v, Unit::Mm, &crate::expr::Env::empty()).unwrap();
        let pid = id("p");
        let mut list = crate::part::order(s.project().part(&pid).unwrap()).unwrap();
        if !list.contains(&id(f)) {
            list.push(id(f));
        }
        crate::save::save(s, &pid, &[(&id(f), &feature)], list).unwrap();
    }

    /// Solid `solid` as feature `f` left it, or why it failed.
    fn after(s: &mut Session, f: &str, solid: &str) -> Result<Built, crate::error::Error> {
        let r = s.rebuilt(&id("p")).unwrap();
        let (_, out) = r.features.iter().find(|(x, _)| *x == id(f)).unwrap();
        out.clone()
            .map(|o| o.solid(&id(solid)).expect("the solid").clone())
    }

    /// The volume a body encloses, in mm³, meshed finely; the body
    /// checks clean.
    fn volume(b: &Built) -> f64 {
        assert_eq!(ryukei::check::check_intersections(&b.body), []);
        let m =
            ryukei::mesh::tessellate(&b.body, &ryukei::mesh::MeshParams::new(2e-6, 0.1)).unwrap();
        assert!(m.faults.is_empty(), "{:?}", m.faults);
        ryukei_testkit::mesh::volume_and_area(&m).0 * 1e9
    }

    fn near(got: f64, want: f64) {
        assert!((got - want).abs() < 2e-4 * want, "{got} mm³ != {want} mm³");
    }

    /// A hole of diameter 2 mm, 3 mm deep, at `points` of sketch `s`.
    fn hole(points: &[&str]) -> Value {
        json!({"sketch": "s", "points": points, "form": "simple", "diameter": 2,
               "depth": {"blind": 3}, "targets": ["b"]})
    }

    /// The entities pattern `f` made in `b`, by name, with the instance
    /// each came from.
    fn made_by(b: &Built, f: &str) -> BTreeSet<(String, String)> {
        b.origins
            .iter()
            .filter(|(_, o)| o["feature"] == f)
            .map(|(n, o)| (n.clone(), o["instance"].to_string()))
            .collect()
    }

    #[test]
    fn instance_keys_hold_for_unsigned_and_sign_for_negative() {
        let id = |s: &str| Id::parse(s, "feature").unwrap();
        let (p, f, s) = (id("p"), id("grid"), id("h"));
        let pt = Id::parse("p1", "entity").unwrap();
        // The same bytes as before for every index a pattern had.
        let old = |i: u32, j: u32| {
            let mut b = b"ryucad.tool\0p\0grid\0h\0p1\0".to_vec();
            b.extend_from_slice(i.to_string().as_bytes());
            if j > 0 {
                b.push(0);
                b.extend_from_slice(j.to_string().as_bytes());
            }
            b
        };
        for (i, j) in [(1u32, 0u32), (0, 1), (9, 9), (99_999, 0)] {
            assert_eq!(
                super::instance_key(&p, &f, &s, Some(&pt), [i as i32, j as i32]),
                ryukei::name::ToolKey(ryukei::name::OpKey::from_bytes(&old(i, j)).0),
                "{i}, {j}"
            );
        }
        // A fill's negative indices are their own keys: row -1 isn't row 0.
        let a = super::instance_key(&p, &f, &s, Some(&pt), [-1, 0]);
        let b = super::instance_key(&p, &f, &s, Some(&pt), [1, 0]);
        let c = super::instance_key(&p, &f, &s, Some(&pt), [1, -1]);
        assert!(a != b && b != c && a != c);
    }

    #[test]
    fn linear_patterns_repeat_their_seeds() {
        let (_dir, mut s) = crate::hole::tests::drilled();
        let one = PI * 3.0;
        put(&mut s, "h", "hole", hole(&["p1"]));
        let linear = |extra: Value| {
            let mut v = json!({"form": "linear", "features": ["h"], "direction": "x",
                               "spacing": 3, "count": 3, "targets": ["b"]});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        put(&mut s, "pat", "pattern", linear(json!({})));
        let b = after(&mut s, "pat", "b").unwrap();
        near(volume(&b), 1000.0 - 3.0 * one);
        let row = made_by(&b, "pat");
        // A second direction, against y: the first row is named as it was.
        put(
            &mut s,
            "pat",
            "pattern",
            linear(json!({"direction2": "y", "spacing2": 3, "count2": 2, "reverse2": true})),
        );
        let b = after(&mut s, "pat", "b").unwrap();
        near(volume(&b), 1000.0 - 6.0 * one);
        let grid = made_by(&b, "pat");
        let first: BTreeSet<String> = row.iter().map(|(n, _)| n.clone()).collect();
        assert!(
            first.iter().all(|n| grid.iter().any(|(m, _)| m == n)),
            "the first row renamed"
        );
        // Skipping one, or a wider spacing, renames nothing that remains.
        put(
            &mut s,
            "pat",
            "pattern",
            linear(
                json!({"direction2": "y", "spacing2": 3.5, "count2": 2, "reverse2": true,
                          "skip": [[1, 1]]}),
            ),
        );
        let b = after(&mut s, "pat", "b").unwrap();
        near(volume(&b), 1000.0 - 5.0 * one);
        let skipped = made_by(&b, "pat");
        assert!(skipped.is_subset(&grid));
        assert!(skipped.iter().all(|(_, i)| i != "[1,1]"));
        // Several seeds, each repeated: along y, clear of the holes so far
        // (one that lands on a hole already there changes nothing).
        put(&mut s, "h2", "hole", hole(&["p2"]));
        put(
            &mut s,
            "both",
            "pattern",
            json!({"form": "linear", "features": ["h", "h2"], "direction": "y",
                   "spacing": 3, "count": 2, "targets": ["b"]}),
        );
        let b = after(&mut s, "both", "b").unwrap();
        near(volume(&b), 1000.0 - 8.0 * one);
        // The seeds' own bodies are read, not built again.
        let r = s.rebuilt(&id("p")).unwrap();
        assert!(r.output(&id("h")).unwrap().applied().is_some());
    }

    /// Part `p`: a cylinder `b` of radius 10 mm, 5 mm tall, about the z
    /// axis, and a sketch `s` on its top with a point `p1` at (6, 0) mm.
    fn disc() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = crate::testing::fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "cylinder", "id": "b",
                   "params": {"radius": 10, "height": 5}}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "s",
                   "placement": {"origin": [0, 0, 5]}}),
        )
        .unwrap();
        let ops = json!([
            {"op": "add", "type": "point", "at": [6, 0]},
            {"op": "add", "type": "fix", "a": "p1"},
        ]);
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": ops}),
        )
        .unwrap();
        (dir, s)
    }

    #[test]
    fn circular_patterns_turn_about_their_axis() {
        let (_dir, mut s) = disc();
        let disc = PI * 100.0 * 5.0;
        put(&mut s, "h", "hole", hole(&["p1"]));
        let circular = |axis: Value, count: u32, angle: &str| {
            json!({"form": "circular", "features": ["h"], "axis": axis, "count": count,
                   "angle": angle, "targets": ["b"]})
        };
        // Six round the whole turn, about the z axis.
        put(&mut s, "pat", "pattern", circular(json!("z"), 6, "360 deg"));
        let b = after(&mut s, "pat", "b").unwrap();
        near(volume(&b), disc - 6.0 * PI * 3.0);
        // About the cylinder's own side, three over a quarter turn.
        let r = s.rebuilt(&id("p")).unwrap();
        let body = r.output(&id("b")).unwrap().body().unwrap().clone();
        let side = body
            .body
            .faces()
            .find(|f| {
                let face = body.body.face(*f).unwrap();
                matches!(
                    body.body.surface(face.surface),
                    Some(ryukei::geom::Surface::Cylinder(_))
                )
            })
            .unwrap();
        let name = body.body.face(side).unwrap().name.to_string();
        put(
            &mut s,
            "pat",
            "pattern",
            circular(json!({"feature": "b", "name": name}), 3, "90 deg"),
        );
        let b = after(&mut s, "pat", "b").unwrap();
        near(volume(&b), disc - 3.0 * PI * 3.0);
        // Where the instances went: one a quarter turn round, at (0, 6).
        let quarter = b.body.vertices().any(|v| {
            let p = b.body.vertex(v).unwrap().point;
            ryukei::math::hypot(p.x * 1e3, p.y * 1e3 - 6.0) < 1.0 + 1e-6
        });
        assert!(quarter);
    }

    #[test]
    fn mirrors_match_the_same_features_by_hand() {
        let (_dir, mut s) = disc();
        // A countersunk hole and a boss off to one side, mirrored in the
        // yz plane, against both modelled again at the mirrored places.
        put(
            &mut s,
            "h",
            "hole",
            json!({"sketch": "s", "points": ["p1"], "form": "countersink", "diameter": 2,
                   "countersink": {"diameter": 4, "angle": 90},
                   "depth": {"blind": 3}, "targets": ["b"]}),
        );
        put(
            &mut s,
            "boss",
            "box",
            json!({"params": {"x": 2, "y": 3, "z": 2},
                   "placement": {"origin": ["2 mm", "-7 mm", "5 mm"], "x": [1, 0, 0], "z": [0, 0, 1]},
                   "operation": "join", "targets": ["b"]}),
        );
        put(
            &mut s,
            "m",
            "pattern",
            json!({"form": "mirror", "features": ["boss"], "plane": "yz", "targets": ["b"]}),
        );
        put(
            &mut s,
            "mh",
            "pattern",
            json!({"form": "mirror", "features": ["h"], "plane": "yz", "targets": ["b"]}),
        );
        let mirrored = after(&mut s, "mh", "b").unwrap();
        let by_pattern = volume(&mirrored);
        // By hand: the boss's image is the box from x = -4 to -2, and the
        // hole's is at (-6, 0).
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s",
                   "ops": [{"op": "add", "type": "point", "at": [-6, 0]},
                           {"op": "add", "type": "fix", "a": "p2"}]}),
        )
        .unwrap();
        put(
            &mut s,
            "mh",
            "hole",
            json!({"sketch": "s", "points": ["p2"], "form": "countersink", "diameter": 2,
                   "countersink": {"diameter": 4, "angle": 90},
                   "depth": {"blind": 3}, "targets": ["b"]}),
        );
        put(
            &mut s,
            "m",
            "box",
            json!({"params": {"x": 2, "y": 3, "z": 2},
                   "placement": {"origin": ["-4 mm", "-7 mm", "5 mm"], "x": [1, 0, 0], "z": [0, 0, 1]},
                   "operation": "join", "targets": ["b"]}),
        );
        let by_hand = volume(&after(&mut s, "mh", "b").unwrap());
        near(by_pattern, by_hand);
        let counts = |b: &Built| {
            let c = b.body.counts();
            (c.faces, c.edges, c.vertices)
        };
        assert_eq!(
            counts(&mirrored),
            counts(&after(&mut s, "mh", "b").unwrap())
        );
    }

    #[test]
    fn instances_that_touch_are_named() {
        let (_dir, mut s) = crate::hole::tests::drilled();
        put(&mut s, "h", "hole", hole(&["p1"]));
        // Holes 2 mm across, 2 mm apart, touch: the kernel refuses, and
        // the error says which instance alone it refuses.
        put(
            &mut s,
            "pat",
            "pattern",
            json!({"form": "linear", "features": ["h"], "direction": "y", "spacing": 2,
                   "count": 2, "reverse": true, "targets": ["b"]}),
        );
        let e = after(&mut s, "pat", "b").unwrap_err();
        assert_eq!(e.code, Code::BooleanFailed, "{e}");
        assert_eq!(
            (&e.details["seed"], &e.details["instance"]),
            (&json!("h"), &json!([1]))
        );
    }

    #[test]
    fn a_through_next_instance_off_the_part_is_skipped() {
        let (_dir, mut s) = crate::hole::tests::drilled();
        let mut h = hole(&["p1"]);
        h["depth"] = json!("through_next");
        put(&mut s, "h", "hole", h);
        // Instance [1] lands 30 mm along x, off the 20 mm box: its axis
        // meets nothing, so it is skipped (#816) and the box keeps the
        // seed's hole alone.
        put(
            &mut s,
            "pat",
            "pattern",
            json!({"form": "linear", "features": ["h"], "direction": "x",
                   "spacing": 30, "count": 2, "targets": ["b"]}),
        );
        let seeded = after(&mut s, "h", "b").unwrap();
        assert_eq!(after(&mut s, "pat", "b").unwrap().hash, seeded.hash);
        let w = s.rebuilt(&id("p")).unwrap().warnings(&id("p"));
        let w: Vec<&Value> = w.iter().filter(|x| x["feature"] == "pat").collect();
        assert_eq!(
            (&w[0]["code"], &w[0]["seed"], &w[0]["instance"]),
            (&json!("feature_no_effect"), &json!("h"), &json!([1])),
            "{w:?}"
        );
    }

    #[test]
    fn a_seed_that_drilled_nothing_is_refused_by_name() {
        let (_dir, mut s) = crate::hole::tests::drilled();
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s",
                   "ops": [{"op": "add", "type": "point", "at": [40, 5]}]}),
        )
        .unwrap();
        let mut h = hole(&["p5"]);
        h["depth"] = json!("through_next");
        put(&mut s, "h", "hole", h);
        put(
            &mut s,
            "pat",
            "pattern",
            json!({"form": "linear", "features": ["h"], "direction": "x",
                   "spacing": 30, "count": 2, "reverse": true, "targets": ["b"]}),
        );
        let e = after(&mut s, "pat", "b").unwrap_err();
        assert_eq!(
            (e.code, e.details["seed"].as_str()),
            (Code::OperationNoEffect, Some("h")),
            "{e}"
        );
    }

    #[test]
    fn a_blind_seed_that_misses_still_patterns_onto_the_part() {
        let (_dir, mut s) = crate::hole::tests::drilled();
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s",
                   "ops": [{"op": "add", "type": "point", "at": [40, 5]}]}),
        )
        .unwrap();
        // The seed at p5 lies off the box and drills nothing; its
        // instance 30 mm back lands at (10, 5), on it.
        put(&mut s, "h", "hole", hole(&["p5"]));
        put(
            &mut s,
            "pat",
            "pattern",
            json!({"form": "linear", "features": ["h"], "direction": "x",
                   "spacing": 30, "count": 2, "reverse": true, "targets": ["b"]}),
        );
        let seed = after(&mut s, "h", "b").unwrap();
        let pat = after(&mut s, "pat", "b").unwrap();
        assert!(
            pat.body.faces().count() > seed.body.faces().count(),
            "the instance drills the box"
        );
    }

    #[test]
    fn patterns_that_wont_do() {
        let (_dir, mut s) = crate::hole::tests::drilled();
        put(&mut s, "h", "hole", hole(&["p1"]));
        let linear = |features: Value, extra: Value| {
            let mut v = json!({"form": "linear", "features": features, "direction": "x",
                               "spacing": 3, "count": 2, "targets": ["b"]});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        // An instance off the box cuts nothing (#816): skipped with a
        // warning saying which, and the box passes through as the seed
        // left it.
        put(
            &mut s,
            "pat",
            "pattern",
            linear(json!(["h"]), json!({"spacing": 30})),
        );
        let seeded = after(&mut s, "h", "b").unwrap();
        assert_eq!(after(&mut s, "pat", "b").unwrap().hash, seeded.hash);
        let w = s.rebuilt(&id("p")).unwrap().warnings(&id("p"));
        let w: Vec<&Value> = w.iter().filter(|x| x["feature"] == "pat").collect();
        assert_eq!(
            (&w[0]["code"], &w[0]["seed"], &w[0]["instance"]),
            (&json!("feature_no_effect"), &json!("h"), &json!([1])),
            "{w:?}"
        );
        // Every instance skipped leaves nothing to do.
        put(
            &mut s,
            "pat",
            "pattern",
            linear(json!(["h"]), json!({"skip": [1]})),
        );
        let e = after(&mut s, "pat", "b").unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::OperationNoEffect, Some("/skip"))
        );
        // A seed that founds a solid, or acts elsewhere; parallel
        // directions; a direction that is no direction.
        let r = s.rebuilt(&id("p")).unwrap();
        let body = r.output(&id("b")).unwrap().body().unwrap().clone();
        let vertex = body.body.vertices().next().unwrap();
        let vertex = body.body.vertex(vertex).unwrap().name.to_string();
        for (fields, code, pointer) in [
            (
                linear(json!(["b"]), json!({})),
                Code::ReferenceWrongKind,
                "/features/0",
            ),
            (
                linear(
                    json!(["h"]),
                    json!({"direction2": "x", "spacing2": 1, "count2": 2}),
                ),
                Code::InvalidParam,
                "/direction2",
            ),
        ] {
            put(&mut s, "pat", "pattern", fields.clone());
            let e = after(&mut s, "pat", "b").unwrap_err();
            assert_eq!(
                (e.code, e.details["pointer"].as_str()),
                (code, Some(pointer)),
                "{fields}: {e}"
            );
        }
        put(
            &mut s,
            "pat",
            "pattern",
            linear(
                json!(["h"]),
                json!({"direction": {"feature": "b", "name": vertex}}),
            ),
        );
        let e = after(&mut s, "pat", "b").unwrap_err();
        assert_eq!(
            (e.code, e.details["role"].as_str()),
            (Code::ReferenceWrongKind, Some("direction"))
        );
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "o", "params": {"x": 1, "y": 1, "z": 1},
                   "placement": {"origin": [30, 0, 0]}}),
        )
        .unwrap();
        put(&mut s, "other", "pattern", {
            let mut v = linear(json!(["h"]), json!({}));
            v["targets"] = json!(["o"]);
            v
        });
        let e = after(&mut s, "other", "o").unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::InvalidParam, Some("/targets")),
            "{e}"
        );
    }

    #[test]
    fn a_mirror_is_no_patterns_seed() {
        let (_dir, mut s) = crate::testing::fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        for f in [
            json!({"type": "box", "id": "b", "params": {"x": 2, "y": 2, "z": 2}}),
            json!({"type": "mirror", "id": "m", "solid": "b", "plane": "yz"}),
        ] {
            let mut f = f;
            f["part"] = json!("p");
            call(&mut s, "feature.add", f).unwrap();
        }
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "pattern", "id": "q",
            "features": ["m"], "direction": "x", "spacing": 5, "count": 2}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::ReferenceWrongKind, "{e}");
        assert_eq!(e.details["seed"], "m");
    }
}
