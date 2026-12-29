//! Arcs a fillet's ball stands still at (#1826): of the ball's own
//! radius, between a flat face and the cylinder curving round the ball,
//! so the spine shrinks to a point.

use super::BlendKind;
use super::convex::{Bend, bend};
use super::spec::Spec;
use crate::geom::{Circle, Curve, Point3, Surface, Vector3};
use crate::tol::{ANGULAR_RESOLUTION, LINEAR_RESOLUTION};
use crate::topo::{Body, Sense};

/// Such an arc.
pub(crate) struct StillArc<'a> {
    pub(crate) circle: &'a Circle,
    /// Which of the edge's faces is the flat one.
    pub(crate) flat: usize,
    /// The unit normal of the flat face towards the ball.
    pub(crate) inside: Vector3,
    /// The sphere's sense as a blend face.
    pub(crate) sense: Sense,
}

impl StillArc<'_> {
    /// Where the ball touches the flat face.
    pub(crate) fn pole(&self) -> Point3 {
        self.circle.frame().origin()
    }
}

/// The arc `spec`'s fillet stands still at: its edge a circle of the
/// fillet's radius, within `LINEAR_RESOLUTION`, between a plane and a
/// cylinder curving round the ball, both square to the circle's axis.
/// `None` for any other edge, whose ball travels or doesn't fit.
pub(crate) fn still_arc<'a>(body: &'a Body, spec: &Spec) -> Option<StillArc<'a>> {
    let BlendKind::Fillet { radius } = spec.kind else {
        return None;
    };
    let Curve::Circle(circle) = &body.curves[body.edges[spec.edge].curve] else {
        return None;
    };
    if (circle.radius() - radius).abs() > LINEAR_RESOLUTION {
        return None;
    }
    let faces = spec.faces.map(|f| &body.faces[f]);
    let surfaces = faces.map(|f| &body.surfaces[f.surface]);
    let flat = match surfaces {
        [Surface::Plane(_), Surface::Cylinder(_)] => 0,
        [Surface::Cylinder(_), Surface::Plane(_)] => 1,
        _ => return None,
    };
    let [plane, axis] = [flat, 1 - flat].map(|i| surfaces[i].frame().map(|f| f.z().get()));
    let (plane, axis) = (plane?, axis?);
    let z = circle.frame().z().get();
    let square = |d: Vector3| d.cross(z).length() <= 10.0 * ANGULAR_RESOLUTION;
    if !square(plane) || !square(axis) {
        return None;
    }
    let out = match faces[flat].sense {
        Sense::Forward => plane,
        Sense::Reversed => -plane,
    };
    let (inside, sense) = match bend(body, spec.edge) {
        Ok(Bend::Convex) => (-out, Sense::Forward),
        Ok(Bend::Concave) => (out, Sense::Reversed),
        _ => return None,
    };
    // The ball lies within the cylinder: under a convex edge the solid
    // does, over a concave one the space does.
    (faces[1 - flat].sense == sense).then_some(StillArc {
        circle,
        flat,
        inside,
        sense,
    })
}

/// Gives the fillets the radius of the arcs they stand still at, exactly:
/// every fillet of one radius takes the first such arc's, where all of
/// that radius's arcs agree within `LINEAR_RESOLUTION`. The ball is then
/// tangent to the cylinder and to the fillets beside it, not a few
/// nanometres off, which the self-intersection check can take minutes to
/// certify. No fillet at such an arc built before (#1826), so no other
/// blend's radius moves.
pub(crate) fn settle(body: &Body, specs: &mut [Spec]) {
    let arcs: Vec<(f64, f64)> = specs
        .iter()
        .filter_map(|s| match s.kind {
            BlendKind::Fillet { radius } => Some((radius, still_arc(body, s)?.circle.radius())),
            BlendKind::Chamfer(_) => None,
        })
        .collect();
    for s in specs {
        let BlendKind::Fillet { radius } = &mut s.kind else {
            continue;
        };
        let mut own = arcs
            .iter()
            .filter(|a| a.0.to_bits() == radius.to_bits())
            .map(|a| a.1);
        if let Some(first) = own.next()
            && own.all(|a| (a - first).abs() <= LINEAR_RESOLUTION)
        {
            *radius = first;
        }
    }
}
