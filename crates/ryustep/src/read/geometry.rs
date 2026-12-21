//! STEP's curves and surfaces as ryukei's, in meters and radians.
//!
//! Each entity becomes the ryukei type that is exact for it: placements
//! frames (kept bit for bit where their axes are already unit and
//! perpendicular, as files ryukei writes have them), lines, circles,
//! ellipses, planes, cylinders, cones, spheres and tori; B-splines of
//! every knot form as NURBS (see [`super::spline`]); a surface of linear
//! extrusion of a planar curve an extrusion, and of revolution of a curve
//! in a half-plane through its axis a revolution. A trimmed curve, a
//! rectangular trimmed surface, a curve on a surface and a composite of
//! one segment are their basis: an edge's or a face's own bounds trim it.
//! A polyline is a degree 1 spline on its length. An offset of a plane,
//! cylinder, cone, sphere or torus, or of a line or circle, is exact;
//! any other offset is [`ImportError::NotBounded`].
//!
//! Lengths are multiplied by the context's meters per length unit and
//! angles by its radians per angle unit, once each, when an entity is
//! made.

use super::spline::Raw;
use crate::ImportError;
use crate::schema::{
    BSplineCurve, BSplineSurface, Curve as SCurve, Entities, Entity, Id, Knots, Placement,
    Surface as SSurface,
};
use ryukei::geom::{
    Circle, Circle2, Cone, Curve, Curve2, Cylinder, Ellipse, Ellipse2, Extrusion, Frame, Frame2,
    KnotVector, Line, Line2, NurbsCurve, NurbsCurve2, NurbsSurface, Plane, Point2, Point3,
    Revolution, Sphere, Surface, Torus, UnitVector3, Vector2, Vector3,
};
use std::sync::Arc;

/// How long a chain of bases (a trimmed curve's, an offset's, a
/// rectangular trimmed surface's) may be before it is taken for a cycle:
/// `#81=OFFSET_SURFACE('',#81,1.,.F.)` would otherwise recurse until the
/// stack overflows (#1650).
const DEPTH: usize = 64;

/// Converts geometry of one representation context.
pub(crate) struct Geo<'a> {
    pub(crate) e: &'a Entities,
    /// Meters per length unit.
    pub(crate) length: f64,
    /// Radians per angle unit.
    pub(crate) angle: f64,
}

/// A kernel refusal of `instance`'s geometry.
pub(crate) fn invalid(instance: Id, error: ryukei::Error) -> ImportError {
    match error {
        ryukei::Error::OutsideSizeBox => ImportError::OutsideSizeBox { instance },
        error => ImportError::InvalidGeometry { instance, error },
    }
}

fn unsupported(e: &Entities, id: Id) -> ImportError {
    let name = e.get(id, id).map_or("?", |x| x.kind()).into();
    ImportError::UnsupportedEntity { instance: id, name }
}

impl Geo<'_> {
    /// A `CARTESIAN_POINT` in three dimensions, in meters.
    pub(crate) fn point(&self, id: Id) -> Result<Point3, ImportError> {
        let c = self.e.point(id, id)?.coords();
        if c.len() != 3 {
            return Err(ImportError::WrongEntity {
                instance: id,
                expected: "a point in three dimensions",
            });
        }
        let l = self.length;
        Point3::try_new(c[0] * l, c[1] * l, c[2] * l).map_err(|e| invalid(id, e))
    }

    /// A `DIRECTION` in three dimensions, as written.
    fn vector(&self, id: Id) -> Result<Vector3, ImportError> {
        let c = self.e.direction(id, id)?.coords();
        if c.len() != 3 {
            return Err(ImportError::WrongEntity {
                instance: id,
                expected: "a direction in three dimensions",
            });
        }
        Ok(Vector3::new(c[0], c[1], c[2]))
    }

    /// A direction of unit length: kept bit for bit when it already is,
    /// else normalized.
    pub(crate) fn unit(&self, id: Id) -> Result<UnitVector3, ImportError> {
        let v = self.vector(id)?;
        match UnitVector3::exact(v) {
            Some(u) => Ok(u),
            None => v
                .normalize()
                .ok_or_else(|| invalid(id, ryukei::Error::Degenerate)),
        }
    }

    /// A point that may be moved along the line through it in direction
    /// `d` (`across` false) or within the plane through it normal to `d`
    /// (`across` true), where the file put it outside the size box: moved
    /// to the foot of the world origin there. A line's origin, a plane's
    /// or a cylinder's may lie anywhere along it, and writers put some far
    /// away; a point inside the box is kept bit for bit.
    fn slid(&self, id: Id, d: UnitVector3, across: bool) -> Result<Point3, ImportError> {
        match self.point(id) {
            Err(ImportError::OutsideSizeBox { .. }) => {
                let c = self.e.point(id, id)?.coords();
                let l = self.length;
                let v = Vector3::new(c[0] * l, c[1] * l, c[2] * l);
                let along = d.get() * v.dot(d.get());
                let foot = if across { along } else { v - along };
                Point3::try_new(foot.x, foot.y, foot.z).map_err(|e| invalid(id, e))
            }
            other => other,
        }
    }

    /// An `AXIS2_PLACEMENT_3D` as a frame. A missing axis is `z`; a
    /// missing reference direction is `x`, or `y` where the axis is along
    /// `x` (ISO 10303-42's `first_proj_axis`), or within rounding of it
    /// (writers round an axis along `x` to a few ulps off it).
    pub(crate) fn frame(&self, id: Id) -> Result<Frame, ImportError> {
        self.frame_slid(id, None)
    }

    /// [`Self::frame`], its origin outside the size box moved to the foot
    /// of the world origin along its `z` axis (`Some(false)`, a
    /// cylinder's) or in the plane normal to it (`Some(true)`, a plane's;
    /// see [`Self::slid`]).
    fn frame_slid(&self, id: Id, slide: Option<bool>) -> Result<Frame, ImportError> {
        let Placement::Axis3d {
            location,
            axis,
            ref_direction,
        } = *self.e.placement(id, id)?
        else {
            return Err(crate::schema::wrong(id, "an AXIS2_PLACEMENT_3D"));
        };
        let z = match axis {
            Some(a) => self.unit(a)?,
            None => UnitVector3::Z,
        };
        let origin = match slide {
            Some(across) => self.slid(location, z, across)?,
            None => self.point(location)?,
        };
        let x = match ref_direction {
            Some(r) => self.unit(r)?,
            None if z.get().y == 0.0 && z.get().z == 0.0 => UnitVector3::Y,
            None => UnitVector3::X,
        };
        Frame::from_axes(origin, z, x)
            .or_else(|_| Frame::new(origin, z.get(), x.get()))
            .or_else(|e| match ref_direction {
                None => Frame::new(origin, z.get(), UnitVector3::Y.get()),
                Some(_) => Err(e),
            })
            .map_err(|e| invalid(id, e))
    }

    /// An `AXIS1_PLACEMENT`: its point and direction.
    fn axis(&self, id: Id) -> Result<(Point3, UnitVector3), ImportError> {
        let Placement::Axis1 { location, axis } = *self.e.placement(id, id)? else {
            return Err(crate::schema::wrong(id, "an AXIS1_PLACEMENT"));
        };
        let dir = match axis {
            Some(a) => self.unit(a)?,
            None => UnitVector3::Z,
        };
        Ok((self.point(location)?, dir))
    }

    /// A length, in meters.
    fn len(&self, x: f64) -> f64 {
        x * self.length
    }

    /// A curve in three dimensions.
    pub(crate) fn curve(&self, id: Id) -> Result<Curve, ImportError> {
        self.curve_at(id, 0)
    }

    /// [`Geo::curve`], `depth` bases along a chain.
    fn curve_at(&self, id: Id, depth: usize) -> Result<Curve, ImportError> {
        if depth > DEPTH {
            return Err(ImportError::ReferenceCycle { instance: id });
        }
        let fail = |e| invalid(id, e);
        match self.e.curve(id, id)? {
            SCurve::Line { point, vector } => {
                let Entity::Vector { orientation, .. } = self.e.get(id, *vector)? else {
                    return Err(crate::schema::wrong(*vector, "a VECTOR"));
                };
                let d = self.unit(*orientation)?;
                let p = self.slid(*point, d, false)?;
                Line::from_unit(p, d).map(Curve::Line).map_err(fail)
            }
            SCurve::Circle { position, radius } => {
                Circle::new(self.frame(*position)?, self.len(*radius))
                    .map(Curve::Circle)
                    .map_err(fail)
            }
            SCurve::Ellipse {
                position,
                semi_axis_1,
                semi_axis_2,
            } => {
                let f = self.frame(*position)?;
                let (a, b) = (self.len(*semi_axis_1), self.len(*semi_axis_2));
                // ryukei's major axis is its frame's x: turn the frame a
                // quarter where the file's first axis is the shorter.
                let (f, a, b) = if a >= b {
                    (f, a, b)
                } else {
                    let turned = Frame::new(f.origin(), f.z().get(), f.y().get()).map_err(fail)?;
                    (turned, b, a)
                };
                Ellipse::new(f, a, b).map(Curve::Ellipse).map_err(fail)
            }
            SCurve::BSpline(b) => self.nurbs_curve(id, b).map(|n| Curve::Nurbs(Arc::new(n))),
            SCurve::Trimmed { basis, .. } => self.curve_at(*basis, depth + 1),
            SCurve::OnSurface { curve, .. } => self.curve_at(*curve, depth + 1),
            SCurve::Composite { segments } if segments.len() == 1 => {
                let (_, parent) = self.e.segment(id, segments[0])?;
                self.curve_at(parent, depth + 1)
            }
            SCurve::Polyline { points } => self.polyline(id, points),
            SCurve::Offset {
                basis,
                distance,
                ref_direction: Some(r),
            } => self.offset_curve(id, *basis, self.len(*distance), *r, depth),
            SCurve::Offset { .. } => Err(ImportError::NotBounded { instance: id }),
            _ => Err(unsupported(self.e, id)),
        }
    }

    /// A polyline as a degree 1 spline on its length.
    fn polyline(&self, id: Id, points: &[Id]) -> Result<Curve, ImportError> {
        let pts: Vec<Point3> = points
            .iter()
            .map(|&p| self.point(p))
            .collect::<Result<_, _>>()?;
        let mut knots = vec![0.0];
        for w in pts.windows(2) {
            let d = w[0].distance(w[1]);
            knots.push(knots.last().expect("a knot") + d);
        }
        let mut mults = vec![1; knots.len()];
        mults[0] = 2;
        *mults.last_mut().expect("a knot") = 2;
        let kv = KnotVector::clamped(1, &knots, &mults).map_err(|e| invalid(id, e))?;
        NurbsCurve::new(kv, pts, None)
            .map(|n| Curve::Nurbs(Arc::new(n)))
            .map_err(|e| invalid(id, e))
    }

    /// `OFFSET_CURVE_3D`: the curve moved `d` along `T × ref`, exact for
    /// a line and for a circle about `ref` (or against it).
    fn offset_curve(
        &self,
        id: Id,
        basis: Id,
        d: f64,
        r: Id,
        depth: usize,
    ) -> Result<Curve, ImportError> {
        let fail = |e| invalid(id, e);
        let r = self.unit(r)?;
        match self.curve_at(basis, depth + 1)? {
            Curve::Line(l) => {
                let side = l.dir().get().cross(r.get());
                let side = side
                    .normalize()
                    .ok_or(ImportError::NotBounded { instance: id })?;
                Line::from_unit(l.origin() + side.get() * d, l.dir())
                    .map(Curve::Line)
                    .map_err(fail)
            }
            Curve::Circle(c) => {
                // T × axis is the outward radial direction.
                let along = c.frame().z().dot(r);
                if (along.abs() - 1.0).abs() > 1e-12 {
                    return Err(ImportError::NotBounded { instance: id });
                }
                Circle::new(*c.frame(), c.radius() + d * along.signum())
                    .map(Curve::Circle)
                    .map_err(fail)
            }
            _ => Err(ImportError::NotBounded { instance: id }),
        }
    }

    /// A spline's knots, flat, from the way the file gives them.
    fn flat(
        &self,
        id: Id,
        knots: &Knots,
        degree: usize,
        count: usize,
    ) -> Result<Vec<f64>, ImportError> {
        let n = count;
        let p = degree;
        Ok(match knots {
            Knots::Explicit {
                multiplicities,
                values,
                ..
            } => {
                if multiplicities.len() != values.len() {
                    return Err(ImportError::Malformed {
                        instance: id,
                        attribute: 0,
                        what: "knots and multiplicities of different lengths",
                    });
                }
                values
                    .iter()
                    .zip(multiplicities)
                    .flat_map(|(&k, &m)| core::iter::repeat_n(k, m as usize))
                    .collect()
            }
            Knots::Bezier => (0..n + p + 1)
                .map(|i| if i <= p { 0.0 } else { 1.0 })
                .collect(),
            Knots::Uniform => (0..n + p + 1).map(|i| i as f64 - p as f64).collect(),
            Knots::QuasiUniform => (0..n + p + 1)
                .map(|i| i.saturating_sub(p).min(n - p) as f64)
                .collect(),
        })
    }

    /// Control points with their weights, lengths in meters.
    fn weighted(
        &self,
        points: &[Id],
        weights: Option<&[f64]>,
    ) -> Result<Vec<[f64; 4]>, ImportError> {
        points
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let q = self.point(p)?;
                Ok([q.x, q.y, q.z, weights.map_or(1.0, |w| w[i])])
            })
            .collect()
    }

    fn nurbs_curve(&self, id: Id, b: &BSplineCurve) -> Result<NurbsCurve, ImportError> {
        let p = b.degree as usize;
        let n = b.control_points.len();
        let flat = self.flat(id, &b.knots, p, n)?;
        let pts = self.weighted(&b.control_points, b.weights.as_deref())?;
        let made = Raw {
            degree: p,
            flat,
            points: pts.into_iter().map(|q| vec![q]).collect(),
        }
        .make()
        .map_err(|x| invalid(id, x.0))?;
        let (points, weights) = split(made.points.iter().map(|c| c[0]));
        NurbsCurve::new(made.knots, points, b.weights.is_some().then_some(weights))
            .map_err(|e| invalid(id, e))
    }

    fn nurbs_surface(&self, id: Id, b: &BSplineSurface) -> Result<NurbsSurface, ImportError> {
        let (p, q) = (b.u_degree as usize, b.v_degree as usize);
        let nu = b.control_points.len();
        let nv = b.control_points.first().map_or(0, Vec::len);
        let fu = self.flat(id, &b.u_knots, p, nu)?;
        let fv = self.flat(id, &b.v_knots, q, nv)?;
        let mut rows: Vec<Vec<[f64; 4]>> = Vec::with_capacity(nu);
        for (i, row) in b.control_points.iter().enumerate() {
            let w = b.weights.as_ref().map(|w| &w[i][..]);
            rows.push(self.weighted(row, w)?);
        }
        // Along u, each column (fixed v) a curve; then along v, each row.
        let along_u = Raw {
            degree: p,
            flat: fu,
            points: rows,
        }
        .make_closing()
        .map_err(|x| invalid(id, x.0))?;
        let mu = along_u.points.len();
        let columns: Vec<Vec<[f64; 4]>> = (0..nv)
            .map(|j| (0..mu).map(|i| along_u.points[i][j]).collect())
            .collect();
        let along_v = Raw {
            degree: q,
            flat: fv,
            points: columns,
        }
        .make_closing()
        .map_err(|x| invalid(id, x.0))?;
        let mv = along_v.points.len();
        // Row-major: u index outer.
        let (points, weights) = split(
            (0..mu)
                .flat_map(|i| (0..mv).map(move |j| (i, j)))
                .map(|(i, j)| along_v.points[j][i]),
        );
        NurbsSurface::new(
            [along_u.knots, along_v.knots],
            points,
            b.weights.is_some().then_some(weights),
        )
        .map_err(|e| invalid(id, e))
    }

    /// A surface.
    pub(crate) fn surface(&self, id: Id) -> Result<Surface, ImportError> {
        self.surface_at(id, 0)
    }

    /// [`Geo::surface`], `depth` bases along a chain.
    fn surface_at(&self, id: Id, depth: usize) -> Result<Surface, ImportError> {
        if depth > DEPTH {
            return Err(ImportError::ReferenceCycle { instance: id });
        }
        let fail = |e| invalid(id, e);
        match self.e.surface(id, id)? {
            SSurface::Plane { position } => Ok(Surface::Plane(Plane::new(
                self.frame_slid(*position, Some(true))?,
            ))),
            SSurface::Cylinder { position, radius } => {
                Cylinder::new(self.frame_slid(*position, Some(false))?, self.len(*radius))
                    .map(Surface::Cylinder)
                    .map_err(fail)
            }
            SSurface::Cone {
                position,
                radius,
                semi_angle,
            } => {
                let f = self.frame(*position)?;
                let alpha = semi_angle * self.angle;
                let r = self.len(*radius);
                // A cone given at its apex: its frame moved one radius'
                // worth along the axis, where it has a radius ryukei holds.
                // A radius within resolution of zero is an apex placement
                // that rounding left a hair off (issue #326).
                let (f, r) = if r > ryukei::tol::LINEAR_RESOLUTION {
                    (f, r)
                } else {
                    let h = 1.0;
                    let tan = ryukei::math::tan(alpha);
                    let o = f.origin() + f.z().get() * h;
                    (Frame::from_axes(o, f.z(), f.x()).map_err(fail)?, h * tan)
                };
                Cone::new(f, r, alpha).map(Surface::Cone).map_err(fail)
            }
            SSurface::Sphere { position, radius } => {
                Sphere::new(self.frame(*position)?, self.len(*radius))
                    .map(Surface::Sphere)
                    .map_err(fail)
            }
            SSurface::Torus {
                position,
                major,
                minor,
                select_outer: None,
            } => {
                let (f, a, b) = (self.frame(*position)?, self.len(*major), self.len(*minor));
                // A horn torus touches itself at its axis (issue #311).
                if (a - b).abs() <= ryukei::tol::LINEAR_RESOLUTION {
                    return horn_torus(f, b).map_err(fail);
                }
                Torus::new(f, a, b).map(Surface::Torus).map_err(fail)
            }
            SSurface::BSpline(b) => self
                .nurbs_surface(id, b)
                .map(|n| Surface::Nurbs(Arc::new(n))),
            SSurface::Extrusion { curve, vector } => {
                let c = self.curve(*curve)?;
                let Entity::Vector { orientation, .. } = self.e.get(id, *vector)? else {
                    return Err(crate::schema::wrong(*vector, "a VECTOR"));
                };
                let d = self.unit(*orientation)?;
                // A straight curve swept along a direction across it is
                // the plane through both (issue #314): ryukei's extrusion
                // wants the curve's own plane, which a line hasn't.
                if let Some((o, t)) = straight(&c) {
                    let z = t
                        .get()
                        .cross(d.get())
                        .normalize()
                        .ok_or_else(|| fail(ryukei::Error::Degenerate))?;
                    let frame = Frame::from_axes(o, z, t).map_err(fail)?;
                    return Ok(Surface::Plane(Plane::new(frame)));
                }
                Extrusion::from_unit(c, d)
                    .map(|x| Surface::Extrusion(Arc::new(x)))
                    .map_err(fail)
            }
            SSurface::Revolution { curve, axis } => {
                let c = self.curve(*curve)?;
                let (o, z) = self.axis(*axis)?;
                // A circle in a plane through the axis, touching it: a
                // horn torus by another name (issue #316), which no
                // revolution of the whole circle can be.
                if let Curve::Circle(k) = &c {
                    let (centre, r) = (k.frame().origin(), k.radius());
                    let v = centre - o;
                    let foot = o + z.get() * v.dot(z.get());
                    let across = (centre - foot).length();
                    let tol = ryukei::tol::LINEAR_RESOLUTION;
                    if k.frame().z().get().dot(z.get()).abs() <= ryukei::tol::ANGULAR_RESOLUTION
                        && (k.frame().z().get().dot(v)).abs() <= tol
                        && (across - r).abs() <= tol
                    {
                        let x = (centre - foot)
                            .normalize()
                            .ok_or_else(|| fail(ryukei::Error::Degenerate))?;
                        let f = Frame::from_axes(foot, z, x)
                            .or_else(|_| Frame::new(foot, z.get(), x.get()))
                            .map_err(fail)?;
                        return horn_torus(f, r).map_err(fail);
                    }
                }
                // The frame's x points from the axis to the curve, so the
                // curve lies in its xz half-plane.
                let [t0, t1] = c.domain();
                let mid = if t0.is_finite() && t1.is_finite() {
                    (t0 + t1) / 2.0
                } else {
                    0.0
                };
                // The file's axis kept bit for bit: normalizing it again
                // would move it an ulp each time it is read.
                let d = c.point(mid) - o;
                let x = (d - z.get() * d.dot(z.get()))
                    .normalize()
                    .ok_or_else(|| fail(ryukei::Error::Degenerate))?;
                let frame = Frame::from_axes(o, z, x)
                    .or_else(|_| Frame::new(o, z.get(), x.get()))
                    .map_err(fail)?;
                Revolution::new(frame, c)
                    .map(|r| Surface::Revolution(Arc::new(r)))
                    .map_err(fail)
            }
            SSurface::Offset {
                basis,
                distance,
                crosses,
            } => {
                let base = self.surface_at(*basis, depth + 1)?;
                // STEP offsets along `σ_u × σ_v`; a surface of revolution
                // runs on its curve first, the reverse of ryukei's, so its
                // normal is the reverse too. A spline's, an extrusion's or a
                // revolution's offset is over its whole domain.
                let d = self.len(*distance);
                let d = if matches!(base, Surface::Revolution(_)) {
                    -d
                } else {
                    d
                };
                // One marked as crossing itself may pass its basis's focal
                // surface, as ryukei writes those (design 484).
                let made = if *crosses {
                    base.offset_through(d)
                } else {
                    base.offset(d)
                };
                match made {
                    Some(s) => s.map_err(fail),
                    None => Err(ImportError::NotBounded { instance: id }),
                }
            }
            SSurface::RectangularTrimmed { basis, .. } => self.surface_at(*basis, depth + 1),
            _ => Err(unsupported(self.e, id)),
        }
    }

    /// A curve in a surface's parameter plane, its axes scaled by `scale`;
    /// `None` where a circle or an ellipse would be scaled unevenly (the
    /// pcurve is then found another way).
    pub(crate) fn curve2(&self, id: Id, scale: [f64; 2]) -> Result<Option<Curve2>, ImportError> {
        self.curve2_at(id, scale, 0)
    }

    /// [`Geo::curve2`], `depth` bases along a chain.
    fn curve2_at(
        &self,
        id: Id,
        scale: [f64; 2],
        depth: usize,
    ) -> Result<Option<Curve2>, ImportError> {
        if depth > DEPTH {
            return Err(ImportError::ReferenceCycle { instance: id });
        }
        let fail = |e| invalid(id, e);
        let even = scale[0] == scale[1];
        let point2 = |p: Id| -> Result<Point2, ImportError> {
            let c = self.e.point(id, p)?.coords();
            if c.len() != 2 {
                return Err(crate::schema::wrong(p, "a point in two dimensions"));
            }
            Ok(Point2::new(c[0] * scale[0], c[1] * scale[1]))
        };
        let frame2 = |pl: Id| -> Result<Frame2, ImportError> {
            let Placement::Axis2d {
                location,
                ref_direction,
            } = *self.e.placement(id, pl)?
            else {
                return Err(crate::schema::wrong(pl, "an AXIS2_PLACEMENT_2D"));
            };
            let x = match ref_direction {
                Some(r) => {
                    let c = self.e.direction(pl, r)?.coords();
                    Vector2::new(c[0], *c.get(1).unwrap_or(&0.0))
                }
                None => Vector2::new(1.0, 0.0),
            };
            Frame2::new(point2(location)?, x, true).map_err(fail)
        };
        Ok(match self.e.curve(id, id)? {
            SCurve::Line { point, vector } => {
                let Entity::Vector { orientation, .. } = self.e.get(id, *vector)? else {
                    return Err(crate::schema::wrong(*vector, "a VECTOR"));
                };
                let c = self.e.direction(*vector, *orientation)?.coords();
                let d = Vector2::new(c[0] * scale[0], *c.get(1).unwrap_or(&0.0) * scale[1]);
                Some(Curve2::Line2(Line2::new(point2(*point)?, d).map_err(fail)?))
            }
            SCurve::Circle { position, radius } if even => Some(Curve2::Circle2(
                Circle2::new(frame2(*position)?, radius * scale[0]).map_err(fail)?,
            )),
            SCurve::Ellipse {
                position,
                semi_axis_1,
                semi_axis_2,
            } if even && semi_axis_1 >= semi_axis_2 => Some(Curve2::Ellipse2(
                Ellipse2::new(
                    frame2(*position)?,
                    semi_axis_1 * scale[0],
                    semi_axis_2 * scale[0],
                )
                .map_err(fail)?,
            )),
            SCurve::BSpline(b) => {
                let p = b.degree as usize;
                let flat = self.flat(id, &b.knots, p, b.control_points.len())?;
                let pts: Vec<[f64; 4]> = b
                    .control_points
                    .iter()
                    .enumerate()
                    .map(|(i, &q)| {
                        let q = point2(q)?;
                        Ok([q.x, q.y, 0.0, b.weights.as_ref().map_or(1.0, |w| w[i])])
                    })
                    .collect::<Result<_, ImportError>>()?;
                let made = Raw {
                    degree: p,
                    flat,
                    points: pts.into_iter().map(|q| vec![q]).collect(),
                }
                .make()
                .map_err(|x| invalid(id, x.0))?;
                let pts: Vec<Point2> = made
                    .points
                    .iter()
                    .map(|c| Point2::new(c[0][0], c[0][1]))
                    .collect();
                let w: Vec<f64> = made.points.iter().map(|c| c[0][3]).collect();
                Some(Curve2::Nurbs2(Arc::new(
                    NurbsCurve2::new(made.knots, pts, b.weights.is_some().then_some(w))
                        .map_err(fail)?,
                )))
            }
            SCurve::Trimmed { basis, .. } => self.curve2_at(*basis, scale, depth + 1)?,
            _ => None,
        })
    }
}

/// Points with weights as points and weights.
fn split(h: impl Iterator<Item = [f64; 4]>) -> (Vec<Point3>, Vec<f64>) {
    h.map(|q| (Point3::new(q[0], q[1], q[2]), q[3])).unzip()
}

impl Geo<'_> {
    /// A `SURFACE_OF_REVOLUTION` of a circle that crosses its axis, which
    /// as a whole sweeps a surface folding through the axis at both
    /// crossings: the revolution of the one arc between the crossings
    /// that every point of `at` (a face's vertices and points along its
    /// edges) lies on when turned into the circle's plane, over the
    /// stretch they span and half the way on to each crossing (issue
    /// #316: KiCad's axial inductors draw their ends with arcs of circles
    /// hundreds of millimetres across). `None` for any other surface, and
    /// where `at` doesn't pick one arc (a face using both, or none).
    pub(crate) fn crossing_revolution(
        &self,
        id: Id,
        at: &[Point3],
    ) -> Result<Option<Surface>, ImportError> {
        let fail = |e| invalid(id, e);
        let SSurface::Revolution { curve, axis } = self.e.surface(id, id)? else {
            return Ok(None);
        };
        let Curve::Circle(k) = self.curve(*curve)? else {
            return Ok(None);
        };
        let (o, z) = self.axis(*axis)?;
        let tol = ryukei::tol::LINEAR_RESOLUTION;
        let (centre, r, n) = (k.frame().origin(), k.radius(), k.frame().z().get());
        // In a plane through the axis: across it, `e`.
        if n.dot(z.get()).abs() > ryukei::tol::ANGULAR_RESOLUTION || n.dot(centre - o).abs() > tol {
            return Ok(None);
        }
        let Some(e) = n.cross(z.get()).normalize() else {
            return Ok(None);
        };
        let c = (centre - o).dot(e.get());
        if c.abs() >= r - tol {
            return Ok(None);
        }
        // Which side of the axis each point lies on, turned into the
        // plane: the one whose point is on the circle.
        let on = |q: Point3| (q.distance(centre) - r).abs() <= 100.0 * tol;
        let mut side = None;
        for &p in at {
            let a = (p - o).dot(z.get());
            let rho = ((p - o) - z.get() * a).length();
            if rho <= 100.0 * tol {
                continue;
            }
            let foot = o + z.get() * a;
            let s = match (on(foot + e.get() * rho), on(foot - e.get() * rho)) {
                (true, false) => 1.0,
                (false, true) => -1.0,
                (true, true) => continue,
                (false, false) => return Ok(None),
            };
            match side {
                None => side = Some(s),
                Some(t) if t != s => return Ok(None),
                Some(_) => {}
            }
        }
        let Some(s) = side else {
            return Ok(None);
        };
        // The circle's angle `t` puts it `c + r cos(t - φ)` across the
        // axis: on `e`'s side within `α` of `φ`.
        let (x, y) = (k.frame().x().get(), k.frame().y().get());
        let phi = ryukei::math::atan2(y.dot(e.get()), x.dot(e.get()));
        let alpha = ryukei::math::acos(-c / r);
        let (t0, len) = if s > 0.0 {
            (phi - alpha, 2.0 * alpha)
        } else {
            (phi + alpha, core::f64::consts::TAU - 2.0 * alpha)
        };
        // Only the stretch the face spans, and half the way on to each
        // crossing: the surface stays clear of the axis, so a band's
        // loops fix its region (see healing's orientation).
        let (lo, hi) = at
            .iter()
            .filter_map(|&p| {
                let a = (p - o).dot(z.get());
                let rho = ((p - o) - z.get() * a).length();
                let q = o + z.get() * a + e.get() * (s * rho) - centre;
                let t = ryukei::math::atan2(q.dot(y), q.dot(x));
                (rho > 100.0 * tol).then(|| (t - t0).rem_euclid(core::f64::consts::TAU))
            })
            .fold((len, 0.0f64), |(lo, hi), d| (lo.min(d), hi.max(d)));
        if lo >= hi || hi > len {
            return Ok(None);
        }
        let t0 = (t0 + lo / 2.0).rem_euclid(core::f64::consts::TAU);
        let len = (hi + len) / 2.0 - lo / 2.0;
        let (whole, rp) = k.to_nurbs().map_err(fail)?;
        let arc = whole
            .part([rp.to_nurbs(t0), rp.to_nurbs(t0 + len)])
            .map_err(fail)?;
        let x = if s > 0.0 { e } else { -e };
        let frame = Frame::from_axes(o, z, x)
            .or_else(|_| Frame::new(o, z.get(), x.get()))
            .map_err(fail)?;
        Revolution::new(frame, Curve::Nurbs(Arc::new(arc)))
            .map(|v| Some(Surface::Revolution(Arc::new(v))))
            .map_err(fail)
    }
}

/// A `SURFACE_OF_REVOLUTION` of a circle that crosses its axis, split at
/// the crossings (see [`Geo::crossing_halves`]).
pub(crate) struct Crossing {
    /// The revolution of the arc on the circle's centre's side of the
    /// axis, the larger, between the crossings: poles at both.
    pub(crate) far: Surface,
    /// The revolution of the other arc, the smaller.
    pub(crate) near: Surface,
    /// Where the circle crosses the axis, in the axis's direction.
    pub(crate) ends: [Point3; 2],
    o: Point3,
    z: UnitVector3,
    e: UnitVector3,
    centre: Point3,
    r: f64,
    /// Which side of the axis (along `e`) the near arc lies on.
    near_side: f64,
}

impl Crossing {
    /// Whether `p` (a point of the surface) lies on the near arc's
    /// revolution, turned into the circle's plane; `None` on the axis or
    /// off both arcs.
    pub(crate) fn near_at(&self, p: Point3) -> Option<bool> {
        let tol = ryukei::tol::LINEAR_RESOLUTION;
        let a = (p - self.o).dot(self.z.get());
        let rho = ((p - self.o) - self.z.get() * a).length();
        if rho <= 100.0 * tol {
            return None;
        }
        let foot = self.o + self.z.get() * a;
        let on = |q: Point3| (q.distance(self.centre) - self.r).abs() <= 100.0 * tol;
        let s = match (on(foot + self.e.get() * rho), on(foot - self.e.get() * rho)) {
            (true, false) => 1.0,
            (false, true) => -1.0,
            _ => return None,
        };
        Some(s == self.near_side)
    }
}

impl Geo<'_> {
    /// A `SURFACE_OF_REVOLUTION` of a circle crossing its axis, as two
    /// revolutions of its arcs between the crossings, each with poles
    /// there (issue #316: KiCad's HC33-U crystals bend their leads
    /// tighter than their radius, a quarter of a spindle torus whose faces
    /// wrap round the whole circle). `None` for any other surface.
    pub(crate) fn crossing_halves(&self, id: Id) -> Result<Option<Crossing>, ImportError> {
        let fail = |e| invalid(id, e);
        let SSurface::Revolution { curve, axis } = self.e.surface(id, id)? else {
            return Ok(None);
        };
        let Curve::Circle(k) = self.curve(*curve)? else {
            return Ok(None);
        };
        let (o, z) = self.axis(*axis)?;
        let tol = ryukei::tol::LINEAR_RESOLUTION;
        let (centre, r, n) = (k.frame().origin(), k.radius(), k.frame().z().get());
        if n.dot(z.get()).abs() > ryukei::tol::ANGULAR_RESOLUTION || n.dot(centre - o).abs() > tol {
            return Ok(None);
        }
        let Some(e) = n.cross(z.get()).normalize() else {
            return Ok(None);
        };
        let c = (centre - o).dot(e.get());
        // Clear of the axis, or touching it (a horn torus), is not this.
        if c.abs() >= r - 100.0 * tol || c.abs() <= 100.0 * tol {
            return Ok(None);
        }
        let (x, y) = (k.frame().x().get(), k.frame().y().get());
        let phi = ryukei::math::atan2(y.dot(e.get()), x.dot(e.get()));
        let alpha = ryukei::math::acos(-c / r);
        let (whole, rp) = k.to_nurbs().map_err(fail)?;
        let arc = |s: f64| -> Result<Surface, ImportError> {
            // On `e`'s side within `α` of `φ`, else the rest of the turn.
            let (t0, len) = if s > 0.0 {
                (phi - alpha, 2.0 * alpha)
            } else {
                (phi + alpha, core::f64::consts::TAU - 2.0 * alpha)
            };
            let t0 = t0.rem_euclid(core::f64::consts::TAU);
            let part = whole
                .part([rp.to_nurbs(t0), rp.to_nurbs(t0 + len)])
                .map_err(fail)?;
            let x = if s > 0.0 { e } else { -e };
            let frame = Frame::from_axes(o, z, x)
                .or_else(|_| Frame::new(o, z.get(), x.get()))
                .map_err(fail)?;
            Revolution::new(frame, Curve::Nurbs(Arc::new(part)))
                .map(|v| Surface::Revolution(Arc::new(v)))
                .map_err(fail)
        };
        let far_side = c.signum();
        let a = (centre - o).dot(z.get());
        let h = (r * r - c * c).sqrt();
        let foot = o + z.get() * a;
        Ok(Some(Crossing {
            far: arc(far_side)?,
            near: arc(-far_side)?,
            ends: [foot - z.get() * h, foot + z.get() * h],
            o,
            z,
            e,
            centre,
            r,
            near_side: -far_side,
        }))
    }
}

/// How far from the axis a horn torus's tube is opened: the surface stops
/// where its tube comes within this of the axis.
const HORN_GAP: f64 = 100.0 * ryukei::tol::LINEAR_RESOLUTION;

/// A horn torus (major radius `r` equal to its minor) as a revolution:
/// its tube circle in `frame`'s xz half-plane turned about `frame`'s z,
/// opened by a gap where the circle touches the axis. A curve may meet
/// the axis only at an angle (a pole), and the tube leaves it along the
/// axis, so the arc stops [`HORN_GAP`] short of it either side; faces stay
/// clear of that point, and one that doesn't lies off the surface.
fn horn_torus(frame: Frame, r: f64) -> Result<Surface, ryukei::Error> {
    let cos = 1.0 - HORN_GAP / r;
    if cos.is_nan() || cos <= -1.0 {
        return Err(ryukei::Error::Degenerate);
    }
    let gap = ryukei::math::acos(cos);
    // The circle's angle 0 at the axis point, its angle growing away from
    // it under the tube, so the revolution's normal points out of the tube
    // as the torus's does.
    let centre = frame.origin() + frame.x().get() * r;
    let tube = Circle::new(Frame::from_axes(centre, -frame.y(), -frame.x())?, r)?;
    let (n, rp) = tube.to_nurbs()?;
    let arc = n.part([rp.to_nurbs(gap), rp.to_nurbs(core::f64::consts::TAU - gap)])?;
    Revolution::new(frame, Curve::Nurbs(Arc::new(arc))).map(|v| Surface::Revolution(Arc::new(v)))
}

/// A curve's point and unit direction when it is straight: a line, or a
/// spline whose control points all lie within resolution of the line
/// through its first and last.
fn straight(c: &Curve) -> Option<(Point3, UnitVector3)> {
    match c {
        Curve::Line(l) => Some((l.origin(), l.dir())),
        Curve::Nurbs(n) => {
            let mut pts = n.control_points();
            let a = pts.next()?;
            let b = n.control_points().last()?;
            let t = (b - a).normalize()?;
            pts.all(|p| {
                let v = p - a;
                (v - t.get() * v.dot(t.get())).length() <= ryukei::tol::LINEAR_RESOLUTION
            })
            .then_some((a, t))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::tests::entities;

    /// A placement at (1, 2, 3) about z, and its points and directions.
    const PLACE: &str = "#90=CARTESIAN_POINT('',(1.,2.,3.));#91=DIRECTION('',(0.,0.,1.));\
                         #92=DIRECTION('',(1.,0.,0.));#93=AXIS2_PLACEMENT_3D('',#90,#91,#92);";

    /// The geometry of `data` (with `PLACE`) in millimetres.
    fn mm(data: &str) -> Entities {
        entities(&format!("{PLACE}{data}"))
    }

    fn geo(e: &Entities) -> Geo<'_> {
        Geo {
            e,
            length: 1e-3,
            angle: 1.0,
        }
    }

    fn close(a: Point3, b: Point3) -> bool {
        a.distance(b) <= 1e-15
    }

    #[test]
    fn placements_keep_unit_axes_and_scale_lengths() {
        let e = mm("");
        let f = geo(&e).frame(93).unwrap();
        assert_eq!(f.origin(), Point3::new(1e-3, 2e-3, 3e-3));
        assert_eq!((f.z(), f.x()), (UnitVector3::Z, UnitVector3::X));
        // An axis written without unit length is normalized.
        let e = entities(
            "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,2.));\
             #3=DIRECTION('',(1.,1.,0.));#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);",
        );
        let f = geo(&e).frame(4).unwrap();
        assert_eq!(f.z(), UnitVector3::Z);
        assert!(
            (f.x().get() - Vector3::new(1.0, 1.0, 0.0).normalize().unwrap().get()).length() < 1e-15
        );
    }

    #[test]
    fn a_missing_reference_direction_is_x_unless_the_axis_is_along_it() {
        let frame = |axis: &str| {
            let e = entities(&format!(
                "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',({axis}));\
                 #3=AXIS2_PLACEMENT_3D('',#1,#2,$);"
            ));
            geo(&e).frame(3)
        };
        let f = frame("0.,0.,1.").unwrap();
        assert_eq!((f.z(), f.x()), (UnitVector3::Z, UnitVector3::X));
        // Along x, either way: y, as ISO 10303-42 has it.
        let f = frame("-1.,-0.,0.").unwrap();
        assert_eq!(f.x(), UnitVector3::Y);
        // Within rounding of x, as the NIST test files write it.
        let f = frame("-1.,1.50895664359E-16,1.53552543619E-16").unwrap();
        assert!((f.x().get() - UnitVector3::Y.get()).length() < 1e-15);
        let f = frame("0.0393700787402,-2.41072204557E-018,-0.").unwrap();
        assert!((f.x().get() - UnitVector3::Y.get()).length() < 1e-15);
        // Any other axis takes x, projected.
        let f = frame("1.,0.,1.").unwrap();
        let x = Vector3::new(1.0, 0.0, -1.0).normalize().unwrap().get();
        assert!((f.x().get() - x).length() < 1e-15);
    }

    #[test]
    fn lines_planes_and_cylinders_written_far_away_are_moved_into_the_box() {
        // In metres: a line's origin 5 km off along it, a plane's 5 km off
        // within it, a cylinder's 9 km along its axis.
        let e = entities(
            "#1=CARTESIAN_POINT('',(-3000.,4000.,1.));#2=DIRECTION('',(-0.6,0.8,0.));\
             #3=VECTOR('',#2,1.);#4=LINE('',#1,#3);#5=DIRECTION('',(0.,0.,1.));\
             #6=AXIS2_PLACEMENT_3D('',#1,#5,$);#7=PLANE('',#6);\
             #8=CARTESIAN_POINT('',(1.,2.,9000.));#9=AXIS2_PLACEMENT_3D('',#8,#5,$);\
             #10=CYLINDRICAL_SURFACE('',#9,0.5);",
        );
        let g = Geo {
            e: &e,
            length: 1.0,
            angle: 1.0,
        };
        let Curve::Line(l) = g.curve(4).unwrap() else {
            panic!()
        };
        // The foot of the world origin on the line.
        assert!(l.origin().distance(Point3::new(0.0, 0.0, 1.0)) < 1e-12);
        assert_eq!(l.dir().get(), Vector3::new(-0.6, 0.8, 0.0));
        let p = g.surface(7).unwrap();
        assert!(matches!(p, Surface::Plane(_)));
        assert_eq!(p.frame().unwrap().origin(), Point3::new(0.0, 0.0, 1.0));
        let c = g.surface(10).unwrap();
        assert!(matches!(c, Surface::Cylinder(_)));
        assert_eq!(c.frame().unwrap().origin(), Point3::new(1.0, 2.0, 0.0));
        // Inside the box, an origin is kept as written.
        let e = mm("#1=VECTOR('',#92,7.);#2=LINE('',#90,#1);");
        let Curve::Line(l) = geo(&e).curve(2).unwrap() else {
            panic!()
        };
        assert_eq!(l.origin(), Point3::new(1e-3, 2e-3, 3e-3));
    }

    #[test]
    fn analytic_curves() {
        let e = mm(
            "#1=CIRCLE('',#93,5.);#2=ELLIPSE('',#93,2.,6.);#3=VECTOR('',#92,7.);\
             #4=LINE('',#90,#3);",
        );
        let g = geo(&e);
        let Curve::Circle(c) = g.curve(1).unwrap() else {
            panic!()
        };
        assert_eq!(c.radius(), 5e-3);
        // An ellipse whose first axis is the shorter turns a quarter.
        let Curve::Ellipse(el) = g.curve(2).unwrap() else {
            panic!()
        };
        assert_eq!((el.major(), el.minor()), (6e-3, 2e-3));
        assert!((el.frame().x().get() - Vector3::new(0.0, 1.0, 0.0)).length() < 1e-15);
        assert!(close(
            g.curve(2).unwrap().point(0.0),
            Point3::new(1e-3, 8e-3, 3e-3)
        ));
        // A line runs on its length, whatever the vector's magnitude.
        let l = g.curve(4).unwrap();
        assert!(close(l.point(1e-3), Point3::new(2e-3, 2e-3, 3e-3)));
    }

    #[test]
    fn splines_polylines_and_wrappers() {
        let e = mm(
            "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=CARTESIAN_POINT('',(3.,4.,0.));\
             #5=CARTESIAN_POINT('',(3.,4.,12.));\
             #3=BEZIER_CURVE('',2,(#1,#2,#5),.UNSPECIFIED.,.F.,.F.);\
             #4=POLYLINE('',(#1,#2,#5));#6=TRIMMED_CURVE('',#4,(#1),(#5),.T.,.CARTESIAN.);\
             #7=OFFSET_CURVE_2D('',#3,1.,.F.);",
        );
        let g = geo(&e);
        let b = g.curve(3).unwrap();
        assert_eq!(b.domain(), [0.0, 1.0]);
        assert!(close(b.point(1.0), Point3::new(3e-3, 4e-3, 12e-3)));
        // A polyline is a degree 1 spline on its length: 5 then 12.
        let p = g.curve(4).unwrap();
        assert!((p.domain()[1] - 17e-3).abs() < 1e-15);
        assert!(close(p.point(5e-3), Point3::new(3e-3, 4e-3, 0.0)));
        // A trimmed curve is its basis.
        assert_eq!(g.curve(6).unwrap(), p);
        assert_eq!(g.curve(7), Err(ImportError::NotBounded { instance: 7 }));
    }

    #[test]
    fn analytic_surfaces_and_their_offsets() {
        let e = mm(
            "#1=CYLINDRICAL_SURFACE('',#93,5.);#2=OFFSET_SURFACE('',#1,2.,.F.);\
             #3=CONICAL_SURFACE('',#93,0.,0.5);#4=SPHERICAL_SURFACE('',#93,4.);\
             #5=TOROIDAL_SURFACE('',#93,10.,3.);#6=PLANE('',#93);\
             #7=RECTANGULAR_TRIMMED_SURFACE('',#4,0.,1.,0.,1.,.T.,.T.);",
        );
        let g = geo(&e);
        let Surface::Cylinder(c) = g.surface(2).unwrap() else {
            panic!()
        };
        assert!((c.radius() - 7e-3).abs() < 1e-18);
        // A cone given at its apex is moved along its axis, apex kept.
        let s = g.surface(3).unwrap();
        let Surface::Cone(k) = &s else { panic!() };
        assert_eq!(k.half_angle(), 0.5);
        assert!(close(
            s.point(0.3, k.apex_v()),
            Point3::new(1e-3, 2e-3, 3e-3)
        ));
        assert!(matches!(g.surface(4).unwrap(), Surface::Sphere(_)));
        assert!(matches!(g.surface(5).unwrap(), Surface::Torus(_)));
        assert!(matches!(g.surface(6).unwrap(), Surface::Plane(_)));
        assert_eq!(g.surface(7).unwrap(), g.surface(4).unwrap());
    }

    /// A basis that leads back to itself is a cycle, not a stack overflow
    /// (#1650: the fuzzer's `#81=OFFSET_SURFACE('',#81,1.,.F.)`).
    #[test]
    fn bases_on_a_cycle_are_refused() {
        let e = mm("#1=OFFSET_SURFACE('',#1,1.,.F.);\
             #2=RECTANGULAR_TRIMMED_SURFACE('',#3,0.,1.,0.,1.,.T.,.T.);\
             #3=OFFSET_SURFACE('',#2,1.,.F.);\
             #4=TRIMMED_CURVE('',#4,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);\
             #7=TRIMMED_CURVE('',#7,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);");
        let g = geo(&e);
        for id in [1, 2, 3] {
            let s = g.surface(id);
            assert!(
                matches!(s, Err(ImportError::ReferenceCycle { .. })),
                "#{id}: {s:?}"
            );
        }
        let c = g.curve(4);
        assert!(
            matches!(c, Err(ImportError::ReferenceCycle { .. })),
            "{c:?}"
        );
        let c = g.curve2(7, [1.0, 1.0]);
        assert!(
            matches!(c, Err(ImportError::ReferenceCycle { .. })),
            "{c:?}"
        );
    }

    #[test]
    fn swept_surfaces() {
        let e = mm("#1=CIRCLE('',#93,5.);#2=VECTOR('',#91,1.);\
             #3=SURFACE_OF_LINEAR_EXTRUSION('',#1,#2);\
             #10=DIRECTION('',(0.,1.,0.));#11=AXIS2_PLACEMENT_3D('',#12,#10,#92);\
             #12=CARTESIAN_POINT('',(20.,2.,3.));#13=CIRCLE('',#11,4.);\
             #14=AXIS1_PLACEMENT('',#90,#91);#15=SURFACE_OF_REVOLUTION('',#13,#14);\
             #16=OFFSET_SURFACE('',#3,1.,.F.);#17=OFFSET_SURFACE('',#15,1.,.F.);");
        let g = geo(&e);
        // Offsets of swept surfaces are offsets, along STEP's `σ_u × σ_v`:
        // a revolution's runs on its curve first, the reverse of ryukei's.
        for (base, offset) in [(3, 16), (15, 17)] {
            let (b, o) = (g.surface(base).unwrap(), g.surface(offset).unwrap());
            assert!(matches!(o, Surface::Offset(_)), "{o:?}");
            for (u, v) in [(0.3, 0.2e-3), (2.0, 1.5), (4.0, 3.0)] {
                let e = b.eval(u, v);
                let n = if base == 15 {
                    e.dv.cross(e.du)
                } else {
                    e.du.cross(e.dv)
                };
                let want = e.point + n.normalize().unwrap().get() * 1e-3;
                assert!(close(o.point(u, v), want), "#{offset} at {u}, {v}");
            }
        }
        assert!(matches!(g.surface(3).unwrap(), Surface::Extrusion(_)));
        // A circle in the xz half-plane, turned about z: its frame's x
        // points to it.
        let Surface::Revolution(r) = g.surface(15).unwrap() else {
            panic!()
        };
        assert!((r.frame().x().get() - Vector3::new(1.0, 0.0, 0.0)).length() < 1e-12);
    }

    #[test]
    fn pcurves_scale_by_their_surfaces_units() {
        let e = entities(
            "#1=CARTESIAN_POINT('',(1.,2.));#2=DIRECTION('',(0.,1.));#3=VECTOR('',#2,3.);\
             #4=LINE('',#1,#3);#5=AXIS2_PLACEMENT_2D('',#1,#2);#6=CIRCLE('',#5,2.);",
        );
        let g = Geo {
            e: &e,
            length: 1e-3,
            angle: 1.0,
        };
        let Some(Curve2::Line2(l)) = g.curve2(4, [2.0, 1e-3]).unwrap() else {
            panic!()
        };
        assert_eq!(l.origin(), Point2::new(2.0, 2e-3));
        // A circle scaled unevenly has no circle form.
        assert_eq!(g.curve2(6, [2.0, 1e-3]).unwrap(), None);
        assert!(matches!(
            g.curve2(6, [1e-3, 1e-3]).unwrap(),
            Some(Curve2::Circle2(_))
        ));
    }

    #[test]
    fn a_cone_a_hair_off_its_apex_is_read_at_its_apex() {
        // Issue #326: KiCad's LED_D20.0mm places a cone with a radius of
        // 1.8e-15 at 45 degrees: an apex placement rounding left a hair
        // off zero. A radius within resolution of zero is the apex.
        let e = mm("#1=CONICAL_SURFACE('',#93,1.8E-15,0.785398163397448);\
                    #2=CONICAL_SURFACE('',#93,0.,0.785398163397448);");
        let g = geo(&e);
        let (a, b) = (g.surface(1).unwrap(), g.surface(2).unwrap());
        assert_eq!(a, b);
    }

    #[test]
    fn a_straight_extrusion_is_read_as_its_plane() {
        // Issue #314: KiCad's FFC/FPC connectors extrude a degree 1 spline
        // of two points (and a degree 2 spline of three collinear points)
        // square to itself. A line spans no plane of its own, so it was
        // refused as degenerate; it is the plane through it along the
        // direction.
        let e = mm(
            "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=CARTESIAN_POINT('',(4.,0.,0.));\
                    #3=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#2),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\
                    #4=DIRECTION('',(0.,1.,0.));#5=VECTOR('',#4,1.);\
                    #6=SURFACE_OF_LINEAR_EXTRUSION('',#3,#5);\
                    #7=CARTESIAN_POINT('',(2.,0.,0.));\
                    #8=B_SPLINE_CURVE_WITH_KNOTS('',2,(#1,#7,#2),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);\
                    #9=SURFACE_OF_LINEAR_EXTRUSION('',#8,#5);\
                    #12=DIRECTION('',(1.,0.,0.));#13=VECTOR('',#12,1.);\
                    #10=LINE('',#1,#13);#11=SURFACE_OF_LINEAR_EXTRUSION('',#10,#13);",
        );
        let g = geo(&e);
        for id in [6, 9] {
            let Surface::Plane(p) = g.surface(id).unwrap() else {
                panic!("#{id} is not a plane")
            };
            // The plane holds the curve and the direction: z along x × y.
            assert!((p.frame().z().get() - Vector3::new(0.0, 0.0, 1.0)).length() < 1e-12);
            assert!(close(p.frame().origin(), Point3::new(0.0, 0.0, 0.0)));
        }
        // A line extruded along itself sweeps no surface: still refused.
        assert!(g.surface(11).is_err());
    }

    #[test]
    fn a_horn_torus_is_read_as_its_tube_turned_about_the_axis() {
        // Issue #311: KiCad bends pins round tori whose major radius equals
        // their minor: horn tori, which touch themselves at the axis. Read
        // as the tube circle turned about the axis, opened by a gap where
        // it touches the axis (no curve can leave a pole along the axis).
        let e = mm("#1=TOROIDAL_SURFACE('',#93,2.,2.);");
        let g = geo(&e);
        let s = g.surface(1).unwrap();
        assert!(matches!(s, Surface::Revolution(_)), "{s:?}");
        // Every point lies on the horn torus: (sqrt(x²+y²) - 2)² + z² = 4
        // (mm), about (1, 2, 3) mm.
        let [[u0, u1], [v0, v1]] = s.domain();
        for i in 0..=8 {
            for j in 0..=8 {
                let q = s.point(
                    u0 + (u1 - u0) * i as f64 / 8.0,
                    v0 + (v1 - v0) * j as f64 / 8.0,
                ) - Point3::new(1e-3, 2e-3, 3e-3);
                let rho = (q.x * q.x + q.y * q.y).sqrt() - 2e-3;
                assert!((rho * rho + q.z * q.z - 4e-6).abs() < 1e-15, "({i}, {j})");
            }
        }
        // Its normal points out of the tube, as the torus's would: at the
        // outer equator, away from the axis.
        let (u, v) = s.project(Point3::new(1e-3 + 4.5e-3, 2e-3, 3e-3)).param;
        let n = s.normal(u, v).unwrap();
        assert!(n.get().x > 0.99, "{n:?}");
        // A spindle torus stays refused.
        let e = mm("#1=TOROIDAL_SURFACE('',#93,2.,3.);");
        assert!(geo(&e).surface(1).is_err());
    }
}
