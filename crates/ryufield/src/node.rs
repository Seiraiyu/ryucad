//! The vocabulary of fields (design 1480, "The model"): a fixed set of
//! typed nodes, every length in metres. ryucad turns its feature files'
//! quantities and expressions into these; the kernel never sees units.

use crate::error::FieldError;
use ryukei::geom::{Point3, Rigid};

/// The deepest tree [`Node::check`] accepts: compiling and checking
/// recurse, and no useful field is deeper.
pub const MAX_NODE_DEPTH: usize = 64;

/// A triply periodic minimal surface's level function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tpms {
    /// `sin u cos v + sin v cos w + sin w cos u`.
    Gyroid,
    /// `cos u + cos v + cos w`.
    SchwarzP,
    /// `sin u sin v sin w + sin u cos v cos w + cos u sin v cos w + cos u cos v sin w`.
    Diamond,
}

/// Which smooth combination a [`Node::Blend`] makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendOp {
    Union,
    Intersect,
    Subtract,
}

/// A field: negative inside, positive outside, in metres.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// The TPMS's level function divided by its gradient's length, a
    /// first-order distance to the surface (question 2049), clamped to
    /// the largest cell length. Its period along each axis is `cell`; its
    /// zero set passes through `phase`'s shift of the origin.
    Tpms {
        kind: Tpms,
        cell: [f64; 3],
        phase: [f64; 3],
    },
    /// A wall `thickness` thick centred on `of`'s zero set: `|f| - t/2`.
    Sheet { of: Box<Node>, thickness: f64 },
    /// The side of `of` below `level`: `f - level`.
    Solid { of: Box<Node>, level: f64 },
    /// A box of full `size`, centred on `place`'s origin along its axes.
    Box { place: Rigid, size: [f64; 3] },
    /// A ball of `radius` about `place`'s origin.
    Ball { place: Rigid, radius: f64 },
    /// A capped cylinder along `place`'s z axis, centred on its origin.
    Cylinder {
        place: Rigid,
        radius: f64,
        height: f64,
    },
    /// Everything below `place`'s xy plane (local `z <= 0`).
    HalfSpace { place: Rigid },
    /// `min` of two or more fields.
    Union(Vec<Node>),
    /// `max` of two or more fields.
    Intersect(Vec<Node>),
    /// `max(from, -minus)`.
    Subtract { from: Box<Node>, minus: Box<Node> },
    /// A smooth union, intersection or subtraction of two fields, rounded
    /// by `radius` where they meet (a quadratic smooth minimum).
    Blend {
        of: [Box<Node>; 2],
        radius: f64,
        op: BlendOp,
    },
    /// `f - by`: grows the region by `by` (shrinks it when negative).
    Offset { of: Box<Node>, by: f64 },
    /// A wall `thickness` thick inside `of`'s region: `max(f, -f - t)`.
    Shell { of: Box<Node>, thickness: f64 },
    /// The distance to a mesh (design 1480, "Fields from bodies"):
    /// negative inside when `signed`, which needs a closed mesh.
    Distance {
        source: std::sync::Arc<crate::distance::Source>,
        signed: bool,
    },
}

/// An axis-aligned box, `min <= max` on every axis (or empty).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Aabb {
    /// Whether no point is inside.
    pub fn is_empty(&self) -> bool {
        (0..3).any(|a| self.min[a] > self.max[a])
    }

    /// The smallest box holding both.
    pub fn hull(&self, o: &Self) -> Self {
        Self {
            min: [0, 1, 2].map(|a| self.min[a].min(o.min[a])),
            max: [0, 1, 2].map(|a| self.max[a].max(o.max[a])),
        }
    }

    /// The common part (empty when they don't meet).
    pub fn meet(&self, o: &Self) -> Self {
        Self {
            min: [0, 1, 2].map(|a| self.min[a].max(o.min[a])),
            max: [0, 1, 2].map(|a| self.max[a].min(o.max[a])),
        }
    }

    /// Grown by `d` every way (shrunk when negative).
    pub fn grown(&self, d: f64) -> Self {
        Self {
            min: self.min.map(|x| x - d),
            max: self.max.map(|x| x + d),
        }
    }

    /// The box round `place` applied to the local box `[-h, h]`.
    fn placed(place: &Rigid, h: [f64; 3]) -> Self {
        let mut b = Self {
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
        };
        for k in 0..8 {
            let s = |bit: usize, a: usize| if k & bit == 0 { -h[a] } else { h[a] };
            let p = place.apply_point(Point3::new(s(1, 0), s(2, 1), s(4, 2)));
            for (a, x) in [p.x, p.y, p.z].into_iter().enumerate() {
                b.min[a] = b.min[a].min(x);
                b.max[a] = b.max[a].max(x);
            }
        }
        b
    }
}

/// A positive, finite length, else `reason` at `path`.
fn positive(x: f64, path: &str, name: &str) -> Result<(), FieldError> {
    if x.is_finite() && x > 0.0 {
        Ok(())
    } else {
        Err(FieldError::InvalidNode {
            path: format!("{path}/{name}"),
            reason: "must be a positive length",
        })
    }
}

fn finite(x: f64, path: &str, name: &str) -> Result<(), FieldError> {
    if x.is_finite() {
        Ok(())
    } else {
        Err(FieldError::InvalidNode {
            path: format!("{path}/{name}"),
            reason: "must be finite",
        })
    }
}

fn placed(p: &Rigid, path: &str) -> Result<(), FieldError> {
    let ok = p.orthonormality_error() <= 1e-9
        && [
            p.translation_part().x,
            p.translation_part().y,
            p.translation_part().z,
        ]
        .iter()
        .all(|x| x.is_finite());
    if ok {
        Ok(())
    } else {
        Err(FieldError::InvalidNode {
            path: format!("{path}/place"),
            reason: "must be a rigid placement",
        })
    }
}

impl Node {
    /// Refuses the first parameter out of range, by its path, and trees
    /// deeper than [`MAX_NODE_DEPTH`].
    pub fn check(&self) -> Result<(), FieldError> {
        self.check_at("", 0)
    }

    fn check_at(&self, path: &str, depth: usize) -> Result<(), FieldError> {
        if depth > MAX_NODE_DEPTH {
            return Err(FieldError::InvalidNode {
                path: path.to_string(),
                reason: "the tree is too deep",
            });
        }
        let d = depth + 1;
        match self {
            Node::Tpms { cell, phase, .. } => {
                for a in 0..3 {
                    positive(cell[a], path, &format!("cell/{a}"))?;
                    finite(phase[a], path, &format!("phase/{a}"))?;
                }
                Ok(())
            }
            Node::Sheet { of, thickness } => {
                positive(*thickness, path, "thickness")?;
                of.check_at(&format!("{path}/of"), d)
            }
            Node::Solid { of, level } => {
                finite(*level, path, "level")?;
                of.check_at(&format!("{path}/of"), d)
            }
            Node::Box { place, size } => {
                placed(place, path)?;
                for (a, s) in size.iter().enumerate() {
                    positive(*s, path, &format!("size/{a}"))?;
                }
                Ok(())
            }
            Node::Ball { place, radius } => {
                placed(place, path)?;
                positive(*radius, path, "radius")
            }
            Node::Cylinder {
                place,
                radius,
                height,
            } => {
                placed(place, path)?;
                positive(*radius, path, "radius")?;
                positive(*height, path, "height")
            }
            Node::HalfSpace { place } => placed(place, path),
            Node::Distance { source, signed } => {
                if *signed && !source.closed() {
                    return Err(FieldError::InvalidNode {
                        path: path.to_string(),
                        reason: "an open mesh has no inside: measure to it unsigned",
                    });
                }
                Ok(())
            }
            Node::Union(of) | Node::Intersect(of) => {
                if of.len() < 2 {
                    return Err(FieldError::InvalidNode {
                        path: format!("{path}/of"),
                        reason: "needs two fields or more",
                    });
                }
                for (k, n) in of.iter().enumerate() {
                    n.check_at(&format!("{path}/of/{k}"), d)?;
                }
                Ok(())
            }
            Node::Subtract { from, minus } => {
                from.check_at(&format!("{path}/from"), d)?;
                minus.check_at(&format!("{path}/minus"), d)
            }
            Node::Blend { of, radius, .. } => {
                positive(*radius, path, "radius")?;
                of[0].check_at(&format!("{path}/of/0"), d)?;
                of[1].check_at(&format!("{path}/of/1"), d)
            }
            Node::Offset { of, by } => {
                finite(*by, path, "by")?;
                of.check_at(&format!("{path}/of"), d)
            }
            Node::Shell { of, thickness } => {
                positive(*thickness, path, "thickness")?;
                of.check_at(&format!("{path}/of"), d)
            }
        }
    }

    /// A box outside which the field is positive, or the path of the node
    /// that has none. The kernel also clips every field to this box
    /// ([`crate::Field::new`]), so a body is closed even where a bound is
    /// only as good as the fields' distance estimates.
    pub fn bounds(&self) -> Result<Aabb, FieldError> {
        self.bounds_at("")
    }

    fn bounds_at(&self, path: &str) -> Result<Aabb, FieldError> {
        let none = || {
            Err(FieldError::Unbounded {
                path: path.to_string(),
            })
        };
        match self {
            Node::Tpms { .. } | Node::HalfSpace { .. } => none(),
            Node::Sheet { of, thickness } => {
                Ok(of.bounds_at(&format!("{path}/of"))?.grown(thickness / 2.0))
            }
            Node::Solid { of, level } => {
                Ok(of.bounds_at(&format!("{path}/of"))?.grown(level.max(0.0)))
            }
            Node::Box { place, size } => Ok(Aabb::placed(place, size.map(|s| s / 2.0))),
            Node::Distance { source, .. } => Ok(source.bounds()),
            Node::Ball { place, radius } => Ok(Aabb::placed(place, [*radius; 3])),
            Node::Cylinder {
                place,
                radius,
                height,
            } => Ok(Aabb::placed(place, [*radius, *radius, height / 2.0])),
            Node::Union(of) => {
                let mut b: Option<Aabb> = None;
                for (k, n) in of.iter().enumerate() {
                    let nb = n.bounds_at(&format!("{path}/of/{k}"))?;
                    b = Some(b.map_or(nb, |b| b.hull(&nb)));
                }
                b.map_or_else(none, Ok)
            }
            Node::Intersect(of) => {
                let mut b: Option<Aabb> = None;
                for (k, n) in of.iter().enumerate() {
                    if let Ok(nb) = n.bounds_at(&format!("{path}/of/{k}")) {
                        b = Some(b.map_or(nb, |b| b.meet(&nb)));
                    }
                }
                b.map_or_else(none, Ok)
            }
            Node::Subtract { from, .. } => from.bounds_at(&format!("{path}/from")),
            Node::Blend { of, radius, op } => match op {
                BlendOp::Union => {
                    let a = of[0].bounds_at(&format!("{path}/of/0"))?;
                    let b = of[1].bounds_at(&format!("{path}/of/1"))?;
                    Ok(a.hull(&b).grown(*radius))
                }
                BlendOp::Intersect => {
                    match (
                        of[0].bounds_at(&format!("{path}/of/0")),
                        of[1].bounds_at(&format!("{path}/of/1")),
                    ) {
                        (Ok(a), Ok(b)) => Ok(a.meet(&b)),
                        (Ok(a), Err(_)) | (Err(_), Ok(a)) => Ok(a),
                        (Err(e), Err(_)) => Err(e),
                    }
                }
                BlendOp::Subtract => of[0].bounds_at(&format!("{path}/of/0")),
            },
            Node::Offset { of, by } => Ok(of.bounds_at(&format!("{path}/of"))?.grown(by.max(0.0))),
            Node::Shell { of, .. } => of.bounds_at(&format!("{path}/of")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryukei::geom::Vector3;

    #[test]
    fn a_distance_is_bounded_by_its_mesh_and_signed_only_when_closed() {
        use crate::distance::tests::cube_source;
        let open = std::sync::Arc::new(cube_source([0.0; 3], 1.0, false));
        let n = Node::Distance {
            source: open,
            signed: true,
        };
        assert!(matches!(n.check(), Err(FieldError::InvalidNode { .. })));
        let closed = std::sync::Arc::new(cube_source([1.0; 3], 2.0, true));
        let n = Node::Distance {
            source: closed,
            signed: true,
        };
        n.check().unwrap();
        assert_eq!(n.bounds().unwrap().max, [3.0; 3]);
    }

    fn ball(r: f64) -> Node {
        Node::Ball {
            place: Rigid::IDENTITY,
            radius: r,
        }
    }

    fn gyroid() -> Node {
        Node::Tpms {
            kind: Tpms::Gyroid,
            cell: [0.008; 3],
            phase: [0.0; 3],
        }
    }

    #[test]
    fn a_bad_parameter_is_named_by_its_path() {
        let n = Node::Union(vec![
            ball(0.01),
            Node::Sheet {
                of: Box::new(gyroid()),
                thickness: -1.0,
            },
        ]);
        assert_eq!(
            n.check(),
            Err(FieldError::InvalidNode {
                path: "/of/1/thickness".into(),
                reason: "must be a positive length"
            })
        );
        assert!(matches!(
            Node::Union(vec![ball(1.0)]).check(),
            Err(FieldError::InvalidNode {
                reason: "needs two fields or more",
                ..
            })
        ));
        let mut deep = ball(1.0);
        for _ in 0..=MAX_NODE_DEPTH {
            deep = Node::Offset {
                of: Box::new(deep),
                by: 0.0,
            };
        }
        assert!(deep.check().is_err());
    }

    #[test]
    fn bounds_follow_the_tree() {
        let b = Node::Ball {
            place: Rigid::translation(Vector3::new(1.0, 0.0, 0.0)),
            radius: 0.5,
        }
        .bounds()
        .unwrap();
        assert_eq!(b.min, [0.5, -0.5, -0.5]);
        assert_eq!(b.max, [1.5, 0.5, 0.5]);
        // A gyroid alone has no bound; clipped by a ball it has the ball's.
        assert_eq!(
            gyroid().bounds(),
            Err(FieldError::Unbounded { path: "".into() })
        );
        let clipped = Node::Intersect(vec![gyroid(), ball(0.02)])
            .bounds()
            .unwrap();
        assert_eq!(clipped.max, [0.02; 3]);
        let grown = Node::Offset {
            of: Box::new(ball(1.0)),
            by: 0.25,
        }
        .bounds()
        .unwrap();
        assert_eq!(grown.max, [1.25; 3]);
        assert_eq!(
            Node::Union(vec![ball(1.0), gyroid()]).bounds(),
            Err(FieldError::Unbounded {
                path: "/of/1".into()
            })
        );
    }
}
