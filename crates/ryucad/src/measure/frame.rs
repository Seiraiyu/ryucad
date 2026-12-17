//! `measure`'s frame (design 1087): the axes components are given in.
//! `world`; a datum plane (its frame); a planar face (its surface's frame,
//! placed); a named view (`view:<name>`: its camera's right, up and back);
//! a coordinate system (its axes, and its origin for a single point's
//! coordinates; ryucad 46.C).

use super::locate;
use crate::error::{Code, Error, Result};
use crate::session::Session;
use ryukei::geom::{Surface, Vector3};
use ryukei::measure::Entity;

/// The frame's axes, and a coordinate system's origin.
pub struct Axes(pub [Vector3; 3], pub Option<ryukei::geom::Point3>);

pub fn resolve(s: &mut Session, frame: Option<&str>, part: Option<&str>) -> Result<Axes> {
    let world = Axes(
        [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ],
        None,
    );
    let bad = |f: &str| {
        Error::new(
            Code::InvalidParam,
            format!("frame {f:?}: world, a coordinate system, a datum plane, a planar face, or view:<name>"),
        )
        .with("frame", f)
    };
    let Some(f) = frame.filter(|f| *f != "world") else {
        return Ok(world);
    };
    if let Some(name) = f.strip_prefix("view:") {
        let part = part.ok_or_else(|| bad(f))?;
        let id = crate::doc::id::Id::parse(part, "part")?;
        let c = crate::views::camera(s, &id, name)?;
        let (r, u, fwd) = c.basis();
        let v = |a: [f64; 3]| Vector3::new(a[0], a[1], a[2]);
        return Ok(Axes([v(r), v(u), v(fwd) * -1.0], None));
    }
    if let Some(d) = crate::geometry::locate(s, f)? {
        return match d.geom {
            crate::geometry::Geom::Plane(p) => Ok(Axes(
                [p.frame.x().get(), p.frame.y().get(), p.frame.z().get()],
                d.system.then(|| p.frame.origin()),
            )),
            _ => Err(bad(f)),
        };
    }
    let located = locate(s, f)?;
    let [l] = located.as_slice() else {
        return Err(bad(f));
    };
    let Entity::Face(face) = l.entity else {
        return Err(bad(f));
    };
    let body = &l.built.body;
    let surface = body
        .face(face)
        .and_then(|x| body.surface(x.surface))
        .ok_or_else(|| bad(f))?;
    match surface {
        Surface::Plane(p) => {
            let fr = p.frame();
            let t = |u: ryukei::geom::UnitVector3| l.pose.apply_unit(u).get();
            Ok(Axes([t(fr.x()), t(fr.y()), t(fr.z())], None))
        }
        _ => Err(bad(f)),
    }
}
