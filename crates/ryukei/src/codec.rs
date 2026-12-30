//! Bodies and journals as bytes, for caches outside the kernel.
//!
//! [`encode_body`] writes every array of a [`Body`] as stored, tombstones
//! included, so IDs and [`Body::compact`] behave the same after
//! [`decode_body`]; every float by its bits; names, tolerances, pcurves
//! and recipes; and each geometry an `Arc` shares (a NURBS, a swept
//! surface, a pipe) once, later uses referring back to it, so a decoded
//! body shares what the encoded one did. `decode_body(&encode_body(b))`
//! dumps exactly as `b` does.
//!
//! [`encode_mesh`] writes a [`BodyMesh`] the same way, for a cache of
//! display meshes beside the bodies they mesh, [`encode_rigid`] a
//! [`Rigid`] motion, for callers that keep where they placed a body, and
//! [`encode_flat_map`] a sheet's [`FlatMap`], what refolding its flat
//! needs, and [`encode_flat_pattern`] its [`FlatPattern`], and
//! [`encode_projection`] a view's [`Projection`], for a cache of
//! drawings' views (design 417).
//!
//! The format starts with `ryukei.body.1` (`ryukei.journal.1` for a
//! [`Journal`], `ryukei.mesh.1` for a mesh); integers are little-endian, counts `u32`, an absent ID
//! `u32::MAX`. A format change bumps the version, and bytes of another
//! version are refused, so a cache entry written by another kernel simply
//! misses. The one exception is a mesh's faces drawn as strips, a list
//! after its faults written only when it isn't empty: a mesh without
//! strips has the bytes it always had, and a kernel that drew none
//! refuses one with them (bytes after the end). A new kind of geometry
//! takes a new tag rather than a new version, as a turned offset (tag
//! 13) and a banded pipe (tag 14, design 1448) did: bytes without it
//! read as they always did, and a kernel that knows no such tag refuses
//! it, so its cache misses and rebuilds. These bytes are derived data,
//! never committed, and no file format of their own. Decoding checks lengths, tags, the geometry's own constructors
//! and [`crate::check::check_topology`], and fails with
//! [`Error::InvalidEncoding`], never a panic, whatever the bytes.

use crate::Error;
use crate::check::check_topology;
use crate::geom::offset::Turn;
use crate::geom::{
    Bent, Circle, Circle2, Cone, Curve, Curve2, Cylinder, Ellipse, Ellipse2, Extrusion, Frame,
    Frame2, FrameLaw, KnotVector, Line, Line2, NurbsCurve, NurbsCurve2, NurbsSurface, Offset, Pipe,
    Plane, Point2, Point3, Revolution, Rigid, Sphere, Surface, Sweep, Torus, UnitVector3, Vector2,
    Vector3,
};
use crate::mesh::{BodyMesh, Corner, EdgePolyline, FaceFault, FaceMesh, MeshFaultKind};
use crate::name::{Event, Journal, Name, ToolKey};
use crate::project::{
    Class, Image, ImageCurve, ImageMap, Piece, Projection, Silhouette, Silhouettes, Source,
    Visibility,
};
use crate::sheet_metal::{
    Allowance, BendDirection, BendLine, FlatMap, FlatPattern, PatternLoop, PatternSegment, Strip,
};
use crate::tol::Tolerance;
use crate::topo::{
    Arena, Body, Edge, EdgeId, Face, FaceId, Fin, Id, Loop, Pcurve, Region, RegionKind, Sense,
    Shell, Vertex,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// The first bytes of an encoded body.
pub const BODY_MAGIC: &[u8] = b"ryukei.body.1";
/// The first bytes of an encoded journal.
pub const JOURNAL_MAGIC: &[u8] = b"ryukei.journal.1";
/// The first bytes of an encoded mesh.
pub const MESH_MAGIC: &[u8] = b"ryukei.mesh.1";
/// The first bytes of an encoded flat map.
pub const FLAT_MAP_MAGIC: &[u8] = b"ryukei.flatmap.1";

/// What a sheet's flat pattern's bytes start with.
pub const FLAT_PATTERN_MAGIC: &[u8] = b"ryukei.pattern.1";

/// What a view's projection's bytes start with.
pub const PROJECTION_MAGIC: &[u8] = b"ryukei.projection.1";

fn invalid(what: &'static str) -> Error {
    Error::InvalidEncoding { what }
}

/// The bytes written so far, and the shared geometry already written,
/// by address.
#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    curves: HashMap<usize, u32>,
    curves2: HashMap<usize, u32>,
    surfaces: HashMap<usize, u32>,
    extrusions: HashMap<usize, u32>,
    revolutions: HashMap<usize, u32>,
    pipes: HashMap<usize, u32>,
    sweeps: HashMap<usize, u32>,
    offsets: HashMap<usize, u32>,
    bents: HashMap<usize, u32>,
}

impl Writer {
    fn u8(&mut self, x: u8) {
        self.out.push(x);
    }

    fn u32(&mut self, x: u32) {
        self.out.extend_from_slice(&x.to_le_bytes());
    }

    fn len(&mut self, n: usize) {
        self.u32(u32::try_from(n).expect("fewer than 2^32 items"));
    }

    fn f64(&mut self, x: f64) {
        self.out.extend_from_slice(&x.to_bits().to_le_bytes());
    }

    fn u128(&mut self, x: u128) {
        self.out.extend_from_slice(&x.to_le_bytes());
    }

    fn name(&mut self, n: Name) {
        self.u128(n.to_u128());
    }

    fn names(&mut self, ns: &[Name]) {
        self.len(ns.len());
        for &n in ns {
            self.name(n);
        }
    }

    fn str(&mut self, s: &str) {
        self.len(s.len());
        self.out.extend_from_slice(s.as_bytes());
    }

    fn id<I: Id>(&mut self, id: I) {
        self.len(id.index());
    }

    fn opt<I: Id>(&mut self, id: Option<I>) {
        match id {
            Some(i) => self.id(i),
            None => self.u32(u32::MAX),
        }
    }

    fn sense(&mut self, s: Sense) {
        self.u8(match s {
            Sense::Forward => 0,
            Sense::Reversed => 1,
        });
    }

    fn point(&mut self, p: Point3) {
        self.f64(p.x);
        self.f64(p.y);
        self.f64(p.z);
    }

    fn vector(&mut self, v: Vector3) {
        self.f64(v.x);
        self.f64(v.y);
        self.f64(v.z);
    }

    fn point2(&mut self, p: Point2) {
        self.f64(p.x);
        self.f64(p.y);
    }

    fn frame(&mut self, f: &Frame) {
        self.point(f.origin());
        self.vector(f.z().get());
        self.vector(f.x().get());
    }

    fn frame2(&mut self, f: &Frame2) {
        self.point2(f.origin());
        self.f64(f.x().x);
        self.f64(f.x().y);
        self.u8(u8::from(f.is_ccw()));
    }

    fn knots(&mut self, k: &KnotVector) {
        self.len(k.degree());
        self.u8(u8::from(k.is_periodic()));
        self.len(k.knots().len());
        for (&x, &m) in k.knots().iter().zip(k.mults()) {
            self.f64(x);
            self.len(m);
        }
    }

    fn floats(&mut self, xs: &[f64]) {
        for &x in xs {
            self.f64(x);
        }
    }

    /// Writes a shared value's back reference if `table` has it (tag 1
    /// and its index), else tag 0, records it and lets `write` write it.
    fn shared<T>(
        &mut self,
        arc: &Arc<T>,
        table: fn(&mut Self) -> &mut HashMap<usize, u32>,
        write: impl FnOnce(&mut Self, &T),
    ) {
        let key = Arc::as_ptr(arc) as usize;
        if let Some(&i) = table(self).get(&key) {
            self.u8(1);
            self.u32(i);
            return;
        }
        self.u8(0);
        write(self, arc);
        let t = table(self);
        let i = t.len() as u32;
        t.insert(key, i);
    }

    fn curve(&mut self, c: &Curve) {
        match c {
            Curve::Line(l) => {
                self.u8(0);
                self.point(l.origin());
                self.vector(l.dir().get());
            }
            Curve::Circle(c) => {
                self.u8(1);
                self.frame(c.frame());
                self.f64(c.radius());
            }
            Curve::Ellipse(e) => {
                self.u8(2);
                self.frame(e.frame());
                self.f64(e.major());
                self.f64(e.minor());
            }
            Curve::Nurbs(n) => {
                self.u8(3);
                self.shared(
                    n,
                    |w| &mut w.curves,
                    |w, n| {
                        w.knots(n.knots());
                        w.len(n.control_points().len());
                        for p in n.control_points() {
                            w.point(p);
                        }
                        w.floats(n.weights());
                    },
                );
            }
        }
    }

    fn curve2(&mut self, c: &Curve2) {
        match c {
            Curve2::Line2(l) => {
                self.u8(0);
                self.point2(l.origin());
                self.f64(l.dir().x);
                self.f64(l.dir().y);
            }
            Curve2::Circle2(c) => {
                self.u8(1);
                self.frame2(c.frame());
                self.f64(c.radius());
            }
            Curve2::Ellipse2(e) => {
                self.u8(2);
                self.frame2(e.frame());
                self.f64(e.major());
                self.f64(e.minor());
            }
            Curve2::Nurbs2(n) => {
                self.u8(3);
                self.shared(
                    n,
                    |w| &mut w.curves2,
                    |w, n| {
                        w.knots(n.knots());
                        w.len(n.control_points().len());
                        for p in n.control_points() {
                            w.point2(p);
                        }
                        w.floats(n.weights());
                    },
                );
            }
        }
    }

    fn surface(&mut self, s: &Surface) {
        match s {
            Surface::Plane(p) => {
                self.u8(0);
                self.frame(p.frame());
            }
            Surface::Cylinder(c) => {
                self.u8(1);
                self.frame(s.frame().expect("analytic"));
                self.f64(c.radius());
            }
            Surface::Cone(c) => {
                self.u8(2);
                self.frame(s.frame().expect("analytic"));
                self.f64(c.radius());
                self.f64(c.half_angle());
            }
            Surface::Sphere(c) => {
                self.u8(3);
                self.frame(s.frame().expect("analytic"));
                self.f64(c.radius());
            }
            Surface::Torus(t) => {
                self.u8(4);
                self.frame(s.frame().expect("analytic"));
                self.f64(t.major());
                self.f64(t.minor());
            }
            Surface::Nurbs(n) => {
                self.u8(5);
                self.shared(
                    n,
                    |w| &mut w.surfaces,
                    |w, n| {
                        let [ku, kv] = n.knots();
                        w.knots(ku);
                        w.knots(kv);
                        w.len(n.control_points().len());
                        for p in n.control_points() {
                            w.point(p);
                        }
                        w.floats(n.weights());
                    },
                );
            }
            Surface::Extrusion(e) => {
                self.u8(6);
                self.shared(
                    e,
                    |w| &mut w.extrusions,
                    |w, e| {
                        w.vector(e.dir().get());
                        w.curve(e.curve());
                    },
                );
            }
            Surface::Revolution(r) => {
                self.u8(7);
                self.shared(
                    r,
                    |w| &mut w.revolutions,
                    |w, r| {
                        w.frame(r.frame());
                        w.curve(r.curve());
                    },
                );
            }
            // A pipe on a rail is a kind of its own, so the bytes of a
            // pipe on an analytic anchor are as they were. A banded pipe
            // (a forward fill past its edge's curvature, design 1448) is
            // tag 14, rebuilt over its band, on either anchor.
            Surface::Pipe(p) => {
                debug_assert!(!p.folds(), "a folding pipe is the envelope's alone");
                let tag = match (p.band(), p.rail()) {
                    (Some(_), _) => 14,
                    (None, Some(_)) => 11,
                    (None, None) => 8,
                };
                self.u8(tag);
                self.shared(
                    p,
                    |w| &mut w.pipes,
                    |w, p| {
                        w.f64(p.radius());
                        w.curve(p.spine());
                        w.surface(p.anchor());
                        if p.band().is_some() {
                            w.u8(u8::from(p.rail().is_some()));
                        }
                        if let Some((c, map)) = p.rail() {
                            w.curve2(c);
                            w.floats(&map);
                        }
                        if let Some(band) = p.band() {
                            w.floats(&band);
                        }
                    },
                );
            }
            Surface::Sweep(sw) => {
                self.u8(9);
                self.shared(
                    sw,
                    |w| &mut w.sweeps,
                    |w, sw| {
                        w.curve(sw.profile());
                        w.floats(&sw.profile_range());
                        w.curve(sw.path());
                        w.floats(&sw.path_range());
                        w.frame(sw.start());
                        match sw.law() {
                            FrameLaw::Minimal => w.u8(0),
                            FrameLaw::Binormal(b) => {
                                w.u8(1);
                                w.vector(b.get());
                            }
                        }
                        w.f64(sw.twist());
                        w.f64(sw.scale());
                    },
                );
            }
            // An offset past its base's focal surface (only the global
            // offset's envelope makes one) is tag 13, rebuilt as such; one
            // whose box crosses a fold (ryukei 31.D) is tag 15 with its
            // way, rebuilt by `part_new`.
            Surface::Offset(o) => {
                let tag = match (o.has_folds(), o.passes_focal()) {
                    (true, _) => 15,
                    (false, true) => 13,
                    (false, false) => 10,
                };
                self.u8(tag);
                self.shared(
                    o,
                    |w| &mut w.offsets,
                    |w, o| {
                        w.f64(o.distance());
                        let [u, v] = o.domain();
                        w.floats(&[u[0], u[1], v[0], v[1]]);
                        if o.has_folds() {
                            w.u8(match o.turn() {
                                Turn::Regular => 0,
                                Turn::Inverted => 1,
                                Turn::Turned => 2,
                            });
                        }
                        w.surface(o.base());
                    },
                );
            }
            Surface::Bent(b) => {
                self.u8(12);
                self.shared(
                    b,
                    |w| &mut w.bents,
                    |w, b| {
                        w.frame(b.axis());
                        w.f64(b.radius());
                        w.f64(b.curvature());
                        let [u, v] = b.domain();
                        w.floats(&[u[0], u[1], v[0], v[1]]);
                        w.surface(b.base());
                    },
                );
            }
        }
    }

    /// An arena: its slot count, then each slot's tag (0 a tombstone, 1
    /// live) and record.
    fn arena<I: Id, T>(&mut self, a: &Arena<I, T>, mut write: impl FnMut(&mut Self, &T)) {
        self.len(a.slots().len());
        for slot in a.slots() {
            match slot {
                None => self.u8(0),
                Some(t) => {
                    self.u8(1);
                    write(self, t);
                }
            }
        }
    }
}

/// `body` as bytes (see the module docs).
pub fn encode_body(body: &Body) -> Vec<u8> {
    let mut w = Writer::default();
    w.out.extend_from_slice(BODY_MAGIC);
    w.arena(&body.regions, |w, r| {
        w.u8(match r.kind {
            RegionKind::Void => 0,
            RegionKind::Solid => 1,
        });
        w.opt(r.first_shell);
    });
    w.arena(&body.shells, |w, s| {
        w.id(s.region);
        w.id(s.next);
        w.id(s.prev);
        w.opt(s.first_face);
    });
    w.arena(&body.faces, |w, f| {
        w.id(f.shell);
        w.id(f.next);
        w.id(f.prev);
        w.opt(f.first_loop);
        w.id(f.surface);
        w.sense(f.sense);
        w.name(f.name);
    });
    w.arena(&body.loops, |w, l| {
        w.id(l.face);
        w.id(l.next);
        w.id(l.prev);
        w.opt(l.first_fin);
        w.opt(l.vertex);
    });
    w.arena(&body.fins, |w, f| {
        w.id(f.loop_);
        w.id(f.edge);
        w.sense(f.sense);
        w.id(f.next);
        w.id(f.prev);
        w.id(f.around);
        match f.pcurve {
            None => w.u8(0),
            Some(p) => {
                w.u8(1);
                w.id(p.curve);
                w.f64(p.map[0]);
                w.f64(p.map[1]);
            }
        }
    });
    w.arena(&body.edges, |w, e| {
        w.id(e.fin);
        w.id(e.start);
        w.id(e.end);
        w.id(e.curve);
        w.f64(e.interval[0]);
        w.f64(e.interval[1]);
        w.f64(e.tolerance.get());
        w.name(e.name);
    });
    w.arena(&body.vertices, |w, v| {
        w.point(v.point);
        w.f64(v.tolerance.get());
        w.opt(v.edge);
        w.opt(v.lone);
        w.name(v.name);
    });
    w.arena(&body.curves, Writer::curve);
    w.arena(&body.surfaces, Writer::surface);
    w.arena(&body.curves2, Writer::curve2);
    w.len(body.names.len());
    for (&n, &e) in &body.names {
        w.name(n);
        let (tag, index) = match e {
            crate::topo::EntityId::Face(f) => (0, f.index()),
            crate::topo::EntityId::Edge(e) => (1, e.index()),
            crate::topo::EntityId::Vertex(v) => (2, v.index()),
            _ => unreachable!("only faces, edges and vertices are named"),
        };
        w.u8(tag);
        w.len(index);
    }
    match &body.recipes {
        None => w.u8(0),
        Some(recipes) => {
            w.u8(1);
            w.len(recipes.len());
            for (&n, r) in recipes {
                w.name(n);
                w.str(r);
            }
        }
    }
    w.out
}

/// How deep surfaces may nest inside surfaces when read.
const MAX_NESTING: u32 = 8;

/// The bytes left, and the shared geometry read so far, in order.
struct Reader<'a> {
    bytes: &'a [u8],
    curves: Vec<Arc<NurbsCurve>>,
    curves2: Vec<Arc<NurbsCurve2>>,
    surfaces: Vec<Arc<NurbsSurface>>,
    extrusions: Vec<Arc<Extrusion>>,
    revolutions: Vec<Arc<Revolution>>,
    pipes: Vec<Arc<Pipe>>,
    sweeps: Vec<Arc<Sweep>>,
    offsets: Vec<Arc<Offset>>,
    bents: Vec<Arc<Bent>>,
    /// How deep surfaces read inside surfaces (a pipe's anchor, an
    /// offset's base) are nested now.
    depth: u32,
}

type R<T> = Result<T, Error>;

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            curves: Vec::new(),
            curves2: Vec::new(),
            surfaces: Vec::new(),
            extrusions: Vec::new(),
            revolutions: Vec::new(),
            pipes: Vec::new(),
            sweeps: Vec::new(),
            offsets: Vec::new(),
            bents: Vec::new(),
            depth: 0,
        }
    }

    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        if self.bytes.len() < n {
            return Err(invalid("cut short"));
        }
        let (head, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Ok(head)
    }

    fn magic(&mut self, magic: &[u8]) -> R<()> {
        if self.bytes.starts_with(magic) {
            self.bytes = &self.bytes[magic.len()..];
            Ok(())
        } else {
            Err(invalid("not this format or version"))
        }
    }

    fn end(&self) -> R<()> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(invalid("bytes after the end"))
        }
    }

    fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> R<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// A count of items each at least `min` bytes long, refused when the
    /// bytes left can't hold them (so nothing huge is allocated).
    fn count(&mut self, min: usize) -> R<usize> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min) > self.bytes.len() {
            return Err(invalid("a count longer than the bytes left"));
        }
        Ok(n)
    }

    fn f64(&mut self) -> R<f64> {
        let b = self.take(8)?;
        Ok(f64::from_bits(u64::from_le_bytes(
            b.try_into().expect("8 bytes"),
        )))
    }

    fn finite(&mut self) -> R<f64> {
        let x = self.f64()?;
        if x.is_finite() {
            Ok(x)
        } else {
            Err(invalid("a coordinate that isn't finite"))
        }
    }

    fn u128(&mut self) -> R<u128> {
        let b = self.take(16)?;
        Ok(u128::from_le_bytes(b.try_into().expect("16 bytes")))
    }

    fn name(&mut self) -> R<Name> {
        Ok(Name::from_u128(self.u128()?))
    }

    fn names(&mut self) -> R<Vec<Name>> {
        let n = self.count(16)?;
        (0..n).map(|_| self.name()).collect()
    }

    fn str(&mut self) -> R<String> {
        let n = self.count(1)?;
        let b = self.take(n)?;
        String::from_utf8(b.to_vec()).map_err(|_| invalid("text that isn't UTF-8"))
    }

    fn id<I: Id>(&mut self) -> R<I> {
        let i = self.u32()?;
        if i == u32::MAX {
            return Err(invalid("an ID that must be present is absent"));
        }
        Ok(I::from_index(i as usize))
    }

    fn opt<I: Id>(&mut self) -> R<Option<I>> {
        let i = self.u32()?;
        Ok((i != u32::MAX).then(|| I::from_index(i as usize)))
    }

    fn sense(&mut self) -> R<Sense> {
        match self.u8()? {
            0 => Ok(Sense::Forward),
            1 => Ok(Sense::Reversed),
            _ => Err(invalid("an unknown sense")),
        }
    }

    fn flag(&mut self) -> R<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("a flag that is neither 0 nor 1")),
        }
    }

    fn point(&mut self) -> R<Point3> {
        Ok(Point3::new(self.finite()?, self.finite()?, self.finite()?))
    }

    fn vector(&mut self) -> R<Vector3> {
        Ok(Vector3::new(self.finite()?, self.finite()?, self.finite()?))
    }

    fn unit(&mut self) -> R<UnitVector3> {
        UnitVector3::exact(self.vector()?).ok_or(invalid("a direction that isn't unit"))
    }

    fn point2(&mut self) -> R<Point2> {
        Ok(Point2::new(self.finite()?, self.finite()?))
    }

    fn vector2(&mut self) -> R<Vector2> {
        Ok(Vector2::new(self.finite()?, self.finite()?))
    }

    fn tolerance(&mut self) -> R<Tolerance> {
        Tolerance::new(self.f64()?).map_err(|_| invalid("a tolerance below resolution"))
    }

    fn frame(&mut self) -> R<Frame> {
        let origin = self.point()?;
        let z = self.unit()?;
        let x = self.unit()?;
        Frame::from_axes(origin, z, x).map_err(|_| invalid("a frame that isn't orthonormal"))
    }

    fn frame2(&mut self) -> R<Frame2> {
        let origin = self.point2()?;
        let x = self.vector2()?;
        let ccw = self.flag()?;
        Frame2::exact(origin, x, ccw).ok_or(invalid("a plane frame that isn't unit"))
    }

    fn knots(&mut self) -> R<KnotVector> {
        let degree = self.u32()? as usize;
        let periodic = self.flag()?;
        let n = self.count(12)?;
        let mut knots = Vec::with_capacity(n);
        let mut mults = Vec::with_capacity(n);
        for _ in 0..n {
            knots.push(self.f64()?);
            mults.push(self.u32()? as usize);
        }
        if mults.iter().any(|&m| m > crate::geom::MAX_DEGREE + 1) {
            return Err(invalid("a knot multiplicity past the highest degree"));
        }
        let k = if periodic {
            KnotVector::periodic(degree, &knots, &mults)
        } else {
            KnotVector::clamped(degree, &knots, &mults)
        };
        k.map_err(|_| invalid("a bad knot vector"))
    }

    fn floats(&mut self, n: usize) -> R<Vec<f64>> {
        (0..n).map(|_| self.f64()).collect()
    }

    /// Reads tag 0 and a new value by `read`, recording it in `table`, or
    /// tag 1 and the index of one read before.
    fn shared<T>(
        &mut self,
        table: fn(&mut Self) -> &mut Vec<Arc<T>>,
        read: impl FnOnce(&mut Self) -> R<T>,
    ) -> R<Arc<T>> {
        match self.u8()? {
            0 => {
                let t = Arc::new(read(self)?);
                table(self).push(t.clone());
                Ok(t)
            }
            1 => {
                let i = self.u32()? as usize;
                table(self)
                    .get(i)
                    .cloned()
                    .ok_or(invalid("a reference to geometry not yet read"))
            }
            _ => Err(invalid("an unknown shared tag")),
        }
    }

    fn curve(&mut self) -> R<Curve> {
        let bad = |_| invalid("a curve its constructor refuses");
        Ok(match self.u8()? {
            0 => {
                let origin = self.point()?;
                Curve::Line(Line::from_unit(origin, self.unit()?).map_err(bad)?)
            }
            1 => {
                let f = self.frame()?;
                Curve::Circle(Circle::new(f, self.f64()?).map_err(bad)?)
            }
            2 => {
                let f = self.frame()?;
                let (a, b) = (self.f64()?, self.f64()?);
                Curve::Ellipse(Ellipse::new(f, a, b).map_err(bad)?)
            }
            3 => Curve::Nurbs(self.shared(
                |r| &mut r.curves,
                |r| {
                    let knots = r.knots()?;
                    let n = r.count(24)?;
                    let points = (0..n).map(|_| r.point()).collect::<R<Vec<_>>>()?;
                    let weights = r.floats(n)?;
                    NurbsCurve::new(knots, points, Some(weights)).map_err(bad)
                },
            )?),
            _ => return Err(invalid("an unknown curve kind")),
        })
    }

    fn curve2(&mut self) -> R<Curve2> {
        let bad = |_| invalid("a plane curve its constructor refuses");
        Ok(match self.u8()? {
            0 => {
                let origin = self.point2()?;
                let dir = self.vector2()?;
                Curve2::Line2(Line2::exact(origin, dir).ok_or(invalid("a plane line"))?)
            }
            1 => {
                let f = self.frame2()?;
                Curve2::Circle2(Circle2::new(f, self.f64()?).map_err(bad)?)
            }
            2 => {
                let f = self.frame2()?;
                let (a, b) = (self.f64()?, self.f64()?);
                Curve2::Ellipse2(Ellipse2::new(f, a, b).map_err(bad)?)
            }
            3 => Curve2::Nurbs2(self.shared(
                |r| &mut r.curves2,
                |r| {
                    let knots = r.knots()?;
                    let n = r.count(16)?;
                    let points = (0..n).map(|_| r.point2()).collect::<R<Vec<_>>>()?;
                    let weights = r.floats(n)?;
                    NurbsCurve2::new(knots, points, Some(weights)).map_err(bad)
                },
            )?),
            _ => return Err(invalid("an unknown plane curve kind")),
        })
    }

    fn surface(&mut self) -> R<Surface> {
        if self.depth >= MAX_NESTING {
            return Err(invalid("surfaces nested too deep"));
        }
        self.depth += 1;
        let s = self.surface_inner();
        self.depth -= 1;
        s
    }

    fn surface_inner(&mut self) -> R<Surface> {
        let bad = |_| invalid("a surface its constructor refuses");
        Ok(match self.u8()? {
            0 => Surface::Plane(Plane::new(self.frame()?)),
            1 => {
                let f = self.frame()?;
                Surface::Cylinder(Cylinder::new(f, self.f64()?).map_err(bad)?)
            }
            2 => {
                let f = self.frame()?;
                let (r, a) = (self.f64()?, self.f64()?);
                Surface::Cone(Cone::new(f, r, a).map_err(bad)?)
            }
            3 => {
                let f = self.frame()?;
                Surface::Sphere(Sphere::new(f, self.f64()?).map_err(bad)?)
            }
            4 => {
                let f = self.frame()?;
                let (a, b) = (self.f64()?, self.f64()?);
                Surface::Torus(Torus::new(f, a, b).map_err(bad)?)
            }
            5 => Surface::Nurbs(self.shared(
                |r| &mut r.surfaces,
                |r| {
                    let knots = [r.knots()?, r.knots()?];
                    let n = r.count(24)?;
                    let points = (0..n).map(|_| r.point()).collect::<R<Vec<_>>>()?;
                    let weights = r.floats(n)?;
                    NurbsSurface::new(knots, points, Some(weights)).map_err(bad)
                },
            )?),
            6 => Surface::Extrusion(self.shared(
                |r| &mut r.extrusions,
                |r| {
                    let d = r.unit()?;
                    let curve = r.curve()?;
                    Extrusion::from_unit(curve, d).map_err(bad)
                },
            )?),
            7 => Surface::Revolution(self.shared(
                |r| &mut r.revolutions,
                |r| {
                    let f = r.frame()?;
                    let curve = r.curve()?;
                    Revolution::new(f, curve).map_err(bad)
                },
            )?),
            8 => Surface::Pipe(self.shared(
                |r| &mut r.pipes,
                |r| {
                    let radius = r.f64()?;
                    let spine = r.curve()?;
                    let anchor = r.surface()?;
                    if !matches!(
                        anchor,
                        Surface::Plane(_)
                            | Surface::Cylinder(_)
                            | Surface::Cone(_)
                            | Surface::Sphere(_)
                            | Surface::Torus(_)
                    ) {
                        return Err(invalid("a pipe anchored on a surface that isn't analytic"));
                    }
                    Pipe::new(spine, radius, anchor).map_err(bad)
                },
            )?),
            11 => Surface::Pipe(self.shared(
                |r| &mut r.pipes,
                |r| {
                    let radius = r.f64()?;
                    let spine = r.curve()?;
                    let anchor = r.surface()?;
                    let pcurve = r.curve2()?;
                    let map = [r.finite()?, r.finite()?];
                    Pipe::on_rail(spine, radius, anchor, pcurve, map).map_err(bad)
                },
            )?),
            14 => Surface::Pipe(self.shared(
                |r| &mut r.pipes,
                |r| {
                    let radius = r.f64()?;
                    let spine = r.curve()?;
                    let anchor = r.surface()?;
                    let raw = match r.u8()? {
                        0 => Pipe::new_folding(spine, radius, anchor),
                        1 => {
                            let pcurve = r.curve2()?;
                            let map = [r.finite()?, r.finite()?];
                            Pipe::on_rail_folding(spine, radius, anchor, pcurve, map)
                        }
                        _ => return Err(invalid("a banded pipe's anchor kind")),
                    }
                    .map_err(bad)?;
                    let band = [r.finite()?, r.finite()?];
                    raw.banded(band).map_err(bad)
                },
            )?),
            9 => Surface::Sweep(self.shared(
                |r| &mut r.sweeps,
                |r| {
                    let profile = r.curve()?;
                    let pr = [r.finite()?, r.finite()?];
                    let path = r.curve()?;
                    let sr = [r.finite()?, r.finite()?];
                    let start = r.frame()?;
                    let law = match r.u8()? {
                        0 => FrameLaw::Minimal,
                        1 => FrameLaw::Binormal(r.unit()?),
                        _ => return Err(invalid("an unknown frame law")),
                    };
                    let (twist, scale) = (r.finite()?, r.finite()?);
                    Sweep::new((profile, pr), (path, sr), start, law, twist, scale).map_err(bad)
                },
            )?),
            10 => Surface::Offset(self.shared(
                |r| &mut r.offsets,
                |r| {
                    let d = r.finite()?;
                    let x = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
                    let base = r.surface()?;
                    Offset::new(base, d, [[x[0], x[1]], [x[2], x[3]]]).map_err(bad)
                },
            )?),
            13 => Surface::Offset(self.shared(
                |r| &mut r.offsets,
                |r| {
                    let d = r.finite()?;
                    let x = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
                    let base = r.surface()?;
                    let o =
                        Offset::inverted_new(base, d, [[x[0], x[1]], [x[2], x[3]]]).map_err(bad)?;
                    if !o.passes_focal() {
                        return Err(invalid("a regular offset under tag 13"));
                    }
                    Ok(o)
                },
            )?),
            15 => Surface::Offset(self.shared(
                |r| &mut r.offsets,
                |r| {
                    let d = r.finite()?;
                    let x = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
                    let way = match r.u8()? {
                        0 => Turn::Regular,
                        1 => Turn::Inverted,
                        2 => Turn::Turned,
                        _ => return Err(invalid("an unknown offset way")),
                    };
                    let base = r.surface()?;
                    // unmetered: a decoder takes no meter.
                    let free = crate::work::Meter::free();
                    let o = Offset::part_new(
                        base,
                        d,
                        [[x[0], x[1]], [x[2], x[3]]],
                        way,
                        crate::geom::offset::Watch::polling(&free),
                    )
                    .map_err(bad)?;
                    if !o.has_folds() {
                        return Err(invalid("an offset with no fold under tag 15"));
                    }
                    Ok(o)
                },
            )?),
            12 => Surface::Bent(self.shared(
                |r| &mut r.bents,
                |r| {
                    let axis = r.frame()?;
                    let (radius, curvature) = (r.finite()?, r.finite()?);
                    let x = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
                    let base = r.surface()?;
                    Bent::new(base, axis, radius, curvature, [[x[0], x[1]], [x[2], x[3]]])
                        .map_err(bad)
                },
            )?),
            _ => return Err(invalid("an unknown surface kind")),
        })
    }

    fn arena<I: Id, T>(&mut self, mut read: impl FnMut(&mut Self) -> R<T>) -> R<Arena<I, T>> {
        let n = self.count(1)?;
        let mut slots = Vec::with_capacity(n);
        for _ in 0..n {
            slots.push(match self.u8()? {
                0 => None,
                1 => Some(read(self)?),
                _ => return Err(invalid("an unknown slot tag")),
            });
        }
        Ok(Arena::from_slots(slots))
    }
}

/// The body `bytes` encode (see the module docs). Fails with
/// [`Error::InvalidEncoding`] for bytes [`encode_body`] didn't write, or
/// that describe a body [`check_topology`] refuses.
pub fn decode_body(bytes: &[u8]) -> Result<Body, Error> {
    let mut r = Reader::new(bytes);
    r.magic(BODY_MAGIC)?;
    let regions = r.arena(|r| {
        let kind = match r.u8()? {
            0 => RegionKind::Void,
            1 => RegionKind::Solid,
            _ => return Err(invalid("an unknown region kind")),
        };
        Ok(Region {
            kind,
            first_shell: r.opt()?,
        })
    })?;
    let shells = r.arena(|r| {
        Ok(Shell {
            region: r.id()?,
            next: r.id()?,
            prev: r.id()?,
            first_face: r.opt()?,
        })
    })?;
    let faces = r.arena(|r| {
        Ok(Face {
            shell: r.id()?,
            next: r.id()?,
            prev: r.id()?,
            first_loop: r.opt()?,
            surface: r.id()?,
            sense: r.sense()?,
            name: r.name()?,
        })
    })?;
    let loops = r.arena(|r| {
        Ok(Loop {
            face: r.id()?,
            next: r.id()?,
            prev: r.id()?,
            first_fin: r.opt()?,
            vertex: r.opt()?,
        })
    })?;
    let fins = r.arena(|r| {
        Ok(Fin {
            loop_: r.id()?,
            edge: r.id()?,
            sense: r.sense()?,
            next: r.id()?,
            prev: r.id()?,
            around: r.id()?,
            pcurve: match r.u8()? {
                0 => None,
                1 => Some(Pcurve {
                    curve: r.id()?,
                    map: [r.finite()?, r.finite()?],
                }),
                _ => return Err(invalid("an unknown pcurve tag")),
            },
        })
    })?;
    let edges = r.arena(|r| {
        Ok(Edge {
            fin: r.id()?,
            start: r.id()?,
            end: r.id()?,
            curve: r.id()?,
            interval: [r.finite()?, r.finite()?],
            tolerance: r.tolerance()?,
            name: r.name()?,
        })
    })?;
    let vertices = r.arena(|r| {
        Ok(Vertex {
            point: r.point()?,
            tolerance: r.tolerance()?,
            edge: r.opt()?,
            lone: r.opt()?,
            name: r.name()?,
        })
    })?;
    let curves = r.arena(Reader::curve)?;
    let surfaces = r.arena(Reader::surface)?;
    let curves2 = r.arena(Reader::curve2)?;
    let mut names = BTreeMap::new();
    for _ in 0..r.count(21)? {
        let n = r.name()?;
        let tag = r.u8()?;
        let i = r.u32()? as usize;
        let e = match tag {
            0 => crate::topo::EntityId::Face(Id::from_index(i)),
            1 => crate::topo::EntityId::Edge(Id::from_index(i)),
            2 => crate::topo::EntityId::Vertex(Id::from_index(i)),
            _ => return Err(invalid("an unknown named entity kind")),
        };
        if names.insert(n, e).is_some() {
            return Err(invalid("a name listed twice"));
        }
    }
    let recipes = if r.flag()? {
        let mut recipes = BTreeMap::new();
        for _ in 0..r.count(20)? {
            let n = r.name()?;
            recipes.insert(n, r.str()?);
        }
        Some(recipes)
    } else {
        None
    };
    r.end()?;
    let body = Body {
        regions,
        shells,
        faces,
        loops,
        fins,
        edges,
        vertices,
        curves,
        surfaces,
        curves2,
        names,
        recipes,
    };
    if !check_topology(&body).is_empty() {
        return Err(invalid("a body the structural checks refuse"));
    }
    Ok(body)
}

/// `journal` as bytes: its events in order, each a tag and its names.
pub fn encode_journal(journal: &Journal) -> Vec<u8> {
    let mut w = Writer::default();
    w.out.extend_from_slice(JOURNAL_MAGIC);
    w.len(journal.events().len());
    for e in journal.events() {
        match e {
            Event::Created(n) => {
                w.u8(0);
                w.name(*n);
            }
            Event::Deleted(n) => {
                w.u8(1);
                w.name(*n);
            }
            Event::Modified(n) => {
                w.u8(2);
                w.name(*n);
            }
            Event::Split { parent, children } => {
                w.u8(3);
                w.name(*parent);
                w.names(children);
            }
            Event::Merged { parents, child } => {
                w.u8(4);
                w.names(parents);
                w.name(*child);
            }
            Event::Placed { tool, from, to } => {
                w.u8(5);
                w.u128(tool.0);
                w.name(*from);
                w.name(*to);
            }
            Event::Replaced { old, new } => {
                w.u8(6);
                w.name(*old);
                w.names(new);
            }
        }
    }
    w.out
}

/// The journal `bytes` encode. Fails with [`Error::InvalidEncoding`] for
/// bytes [`encode_journal`] didn't write.
pub fn decode_journal(bytes: &[u8]) -> Result<Journal, Error> {
    let mut r = Reader::new(bytes);
    r.magic(JOURNAL_MAGIC)?;
    let mut journal = Journal::new();
    for _ in 0..r.count(17)? {
        journal.push(match r.u8()? {
            0 => Event::Created(r.name()?),
            1 => Event::Deleted(r.name()?),
            2 => Event::Modified(r.name()?),
            3 => Event::Split {
                parent: r.name()?,
                children: r.names()?,
            },
            4 => Event::Merged {
                parents: r.names()?,
                child: r.name()?,
            },
            5 => Event::Placed {
                tool: ToolKey(r.u128()?),
                from: r.name()?,
                to: r.name()?,
            },
            6 => Event::Replaced {
                old: r.name()?,
                new: r.names()?,
            },
            _ => return Err(invalid("an unknown event")),
        });
    }
    r.end()?;
    Ok(journal)
}

/// `mesh` as bytes: every array in order, floats by their bits.
pub fn encode_mesh(mesh: &BodyMesh) -> Vec<u8> {
    let mut w = Writer::default();
    w.out.extend_from_slice(MESH_MAGIC);
    w.len(mesh.positions.len());
    for &p in &mesh.positions {
        w.point(p);
    }
    w.len(mesh.corners.len());
    for c in &mesh.corners {
        w.u32(c.position);
        w.point2(c.uv);
        w.vector(c.normal.get());
    }
    w.len(mesh.triangles.len());
    for t in &mesh.triangles {
        for &i in t {
            w.u32(i);
        }
    }
    w.len(mesh.faces.len());
    for f in &mesh.faces {
        w.id(f.face);
        w.u32(f.corners.start);
        w.u32(f.corners.end);
        w.u32(f.triangles.start);
        w.u32(f.triangles.end);
    }
    w.len(mesh.edges.len());
    for e in &mesh.edges {
        w.id(e.edge);
        w.len(e.positions.len());
        for (&p, &t) in e.positions.iter().zip(&e.params) {
            w.u32(p);
            w.f64(t);
        }
    }
    w.len(mesh.faults.len());
    for f in &mesh.faults {
        w.id(f.face);
        match f.kind {
            MeshFaultKind::EdgeOffSurface { edge } => {
                w.u8(0);
                w.id(edge);
            }
            MeshFaultKind::BadDomain => w.u8(1),
            MeshFaultKind::RefinementStalled => w.u8(2),
            MeshFaultKind::BoundaryNotResolved { edge } => {
                w.u8(3);
                w.id(edge);
            }
        }
    }
    // The faces drawn as strips, by their place in `faces`: written only
    // when there are some, so a mesh without them has the bytes it had
    // before strips were drawn.
    let strips: Vec<usize> = (0..mesh.faces.len())
        .filter(|&i| mesh.faces[i].strip)
        .collect();
    if !strips.is_empty() {
        w.len(strips.len());
        for i in strips {
            w.len(i);
        }
    }
    w.out
}

/// The mesh `bytes` encode. Fails with [`Error::InvalidEncoding`] for
/// bytes [`encode_mesh`] didn't write, or an index out of range.
pub fn decode_mesh(bytes: &[u8]) -> Result<BodyMesh, Error> {
    let mut r = Reader::new(bytes);
    r.magic(MESH_MAGIC)?;
    let positions = (0..r.count(24)?)
        .map(|_| r.point())
        .collect::<R<Vec<_>>>()?;
    let np = positions.len() as u32;
    let mut corners = Vec::new();
    for _ in 0..r.count(44)? {
        let position = r.u32()?;
        if position >= np {
            return Err(invalid("a corner past the positions"));
        }
        corners.push(Corner {
            position,
            uv: r.point2()?,
            normal: r.unit()?,
        });
    }
    let nc = corners.len() as u32;
    let mut triangles = Vec::new();
    for _ in 0..r.count(12)? {
        let t = [r.u32()?, r.u32()?, r.u32()?];
        if t.iter().any(|&i| i >= nc) {
            return Err(invalid("a triangle past the corners"));
        }
        triangles.push(t);
    }
    let nt = triangles.len() as u32;
    let mut faces = Vec::new();
    for _ in 0..r.count(20)? {
        let face = r.id()?;
        let corners = r.u32()?..r.u32()?;
        let tris = r.u32()?..r.u32()?;
        if corners.start > corners.end || corners.end > nc || tris.start > tris.end || tris.end > nt
        {
            return Err(invalid("a face's range past its arrays"));
        }
        faces.push(FaceMesh {
            face,
            corners,
            triangles: tris,
            strip: false,
        });
    }
    let mut edges = Vec::new();
    for _ in 0..r.count(8)? {
        let edge = r.id()?;
        let n = r.count(12)?;
        let (mut ps, mut ts) = (Vec::with_capacity(n), Vec::with_capacity(n));
        for _ in 0..n {
            let p = r.u32()?;
            if p >= np {
                return Err(invalid("an edge sample past the positions"));
            }
            ps.push(p);
            ts.push(r.finite()?);
        }
        edges.push(EdgePolyline {
            edge,
            positions: ps,
            params: ts,
        });
    }
    let mut faults = Vec::new();
    for _ in 0..r.count(5)? {
        let face = r.id()?;
        let kind = match r.u8()? {
            0 => MeshFaultKind::EdgeOffSurface { edge: r.id()? },
            1 => MeshFaultKind::BadDomain,
            2 => MeshFaultKind::RefinementStalled,
            3 => MeshFaultKind::BoundaryNotResolved { edge: r.id()? },
            _ => return Err(invalid("an unknown mesh fault")),
        };
        faults.push(FaceFault { face, kind });
    }
    if !r.bytes.is_empty() {
        let n = r.count(4)?;
        if n == 0 {
            return Err(invalid("an empty list of strips"));
        }
        let mut last = None;
        for _ in 0..n {
            let i = r.u32()? as usize;
            if i >= faces.len() || last.is_some_and(|l| i <= l) {
                return Err(invalid("a strip past the faces or out of order"));
            }
            faces[i].strip = true;
            last = Some(i);
        }
    }
    r.end()?;
    Ok(BodyMesh {
        positions,
        corners,
        triangles,
        faces,
        edges,
        faults,
    })
}

/// A rigid motion's bits: its rotation matrix row by row, then its
/// translation, each float little-endian.
pub fn encode_rigid(r: &Rigid) -> [u8; 96] {
    let mut out = [0; 96];
    let t = r.translation_part();
    let xs = r
        .rotation_matrix()
        .into_iter()
        .flatten()
        .chain([t.x, t.y, t.z]);
    for (chunk, x) in out.as_chunks_mut::<8>().0.iter_mut().zip(xs) {
        chunk.copy_from_slice(&x.to_bits().to_le_bytes());
    }
    out
}

/// The rigid motion `bytes` encode, bit for bit. Fails with
/// [`Error::InvalidEncoding`] unless there are 96 bytes, every float is
/// finite, and the matrix is a rotation (orthonormal within `1e-9`,
/// determinant positive).
pub fn decode_rigid(bytes: &[u8]) -> Result<Rigid, Error> {
    let mut r = Reader::new(bytes);
    let mut rot = [[0.0; 3]; 3];
    for row in &mut rot {
        for x in row.iter_mut() {
            *x = r.finite()?;
        }
    }
    let t = r.vector()?;
    r.end()?;
    let m = Rigid::from_parts(rot, t);
    let row = |i: usize| Vector3::new(rot[i][0], rot[i][1], rot[i][2]);
    let det = row(0).cross(row(1)).dot(row(2));
    if m.orthonormality_error() > 1e-9 || det <= 0.0 {
        return Err(invalid("a matrix that isn't a rotation"));
    }
    Ok(m)
}

/// A sheet's flat map as bytes: its thickness, each strip (its bend's,
/// near and far flanges' names, its axis and flat frames, radius, angle,
/// developed length, span along its axis and allowance) and each flange's name and motion
/// ([`encode_rigid`]'s bytes).
pub fn encode_flat_map(map: &FlatMap) -> Vec<u8> {
    let mut w = Writer::default();
    w.out.extend_from_slice(FLAT_MAP_MAGIC);
    w.f64(map.thickness);
    w.len(map.strips.len());
    for s in &map.strips {
        w.name(s.bend);
        w.name(s.near);
        w.name(s.far);
        w.frame(&s.axis);
        w.frame(&s.frame);
        w.f64(s.radius);
        w.f64(s.angle);
        w.f64(s.length);
        w.floats(&s.span);
        match s.allowance {
            Allowance::KFactor(k) => {
                w.u8(0);
                w.f64(k);
            }
            Allowance::Length(l) => {
                w.u8(1);
                w.f64(l);
            }
        }
    }
    w.len(map.flanges.len());
    for (n, m) in &map.flanges {
        w.name(*n);
        w.out.extend_from_slice(&encode_rigid(m));
    }
    w.out
}

/// The flat map `bytes` encode, bit for bit. Fails with
/// [`Error::InvalidEncoding`] for bytes of another format or version, cut
/// short or running on, or holding a thickness, radius, angle or length
/// that isn't positive and finite, an angle past half a turn, an
/// allowance out of range, a frame that isn't orthonormal or a motion that
/// isn't a rotation.
pub fn decode_flat_map(bytes: &[u8]) -> Result<FlatMap, Error> {
    let mut r = Reader::new(bytes);
    r.magic(FLAT_MAP_MAGIC)?;
    let positive = |x: f64| {
        if x > 0.0 && x.is_finite() {
            Ok(x)
        } else {
            Err(invalid("a size that isn't positive"))
        }
    };
    let thickness = positive(r.f64()?)?;
    let n = r.count(48 + 2 * 72 + 49)?;
    let mut strips = Vec::with_capacity(n);
    for _ in 0..n {
        let (bend, near, far) = (r.name()?, r.name()?, r.name()?);
        let axis = r.frame()?;
        let frame = r.frame()?;
        let radius = positive(r.f64()?)?;
        let angle = positive(r.f64()?)?;
        if angle > core::f64::consts::PI + 1e-9 {
            return Err(invalid("a bend past half a turn"));
        }
        let length = positive(r.f64()?)?;
        let span = [r.finite()?, r.finite()?];
        if span[0] >= span[1] {
            return Err(invalid("a strip running no way along its bend"));
        }
        let allowance = match r.u8()? {
            0 => Allowance::KFactor(r.finite()?),
            1 => Allowance::Length(r.finite()?),
            _ => return Err(invalid("an unknown allowance")),
        };
        if allowance.length(radius, thickness, angle).is_none() {
            return Err(invalid("an allowance out of range"));
        }
        strips.push(Strip {
            bend,
            near,
            far,
            axis,
            frame,
            radius,
            angle,
            length,
            span,
            allowance,
        });
    }
    let n = r.count(16 + 96)?;
    let mut flanges = Vec::with_capacity(n);
    for _ in 0..n {
        let name = r.name()?;
        let m = decode_rigid(r.take(96)?)?;
        flanges.push((name, m));
    }
    r.end()?;
    Ok(FlatMap {
        thickness,
        strips,
        flanges,
    })
}

/// A sheet's flat pattern as bytes: its frame and thickness, its bounds,
/// each loop (whether it is an outline, each segment's edge name, plane
/// curve and run `t0` to `t1`) and each bend line (its bend's name, its
/// ends, its edges' names, direction, angle, radius, developed length and
/// allowance). Curves a NURBS shares are written once.
pub fn encode_flat_pattern(p: &FlatPattern) -> Vec<u8> {
    let mut w = Writer::default();
    w.out.extend_from_slice(FLAT_PATTERN_MAGIC);
    w.frame(&p.frame);
    w.f64(p.thickness);
    w.point2(p.bounds.min());
    w.point2(p.bounds.max());
    w.len(p.loops.len());
    for l in &p.loops {
        w.u8(u8::from(l.outer));
        w.len(l.segments.len());
        for s in &l.segments {
            w.name(s.edge);
            w.curve2(&s.curve);
            w.f64(s.t0);
            w.f64(s.t1);
        }
    }
    w.len(p.bend_lines.len());
    for b in &p.bend_lines {
        w.name(b.bend);
        w.point2(b.start);
        w.point2(b.end);
        w.names(&b.edges);
        w.u8(match b.direction {
            BendDirection::Up => 0,
            BendDirection::Down => 1,
        });
        w.f64(b.angle);
        w.f64(b.radius);
        w.f64(b.length);
        match b.allowance {
            Allowance::KFactor(k) => {
                w.u8(0);
                w.f64(k);
            }
            Allowance::Length(l) => {
                w.u8(1);
                w.f64(l);
            }
        }
    }
    w.out
}

/// The flat pattern `bytes` encode, bit for bit. Fails with
/// [`Error::InvalidEncoding`] for bytes of another format or version, cut
/// short or running on, or holding a thickness, radius, angle or length
/// that isn't positive and finite, an angle past half a turn, a run that
/// isn't finite, a frame that isn't orthonormal or a curve its constructor
/// refuses.
pub fn decode_flat_pattern(bytes: &[u8]) -> Result<FlatPattern, Error> {
    let mut r = Reader::new(bytes);
    r.magic(FLAT_PATTERN_MAGIC)?;
    let positive = |x: f64| {
        if x > 0.0 && x.is_finite() {
            Ok(x)
        } else {
            Err(invalid("a size that isn't positive"))
        }
    };
    let frame = r.frame()?;
    let thickness = positive(r.f64()?)?;
    let (lo, hi) = (r.point2()?, r.point2()?);
    let bounds = crate::geom::Box2::new(lo, hi);
    let n = r.count(5)?;
    let mut loops = Vec::with_capacity(n);
    for _ in 0..n {
        let outer = r.flag()?;
        let m = r.count(16 + 1 + 16)?;
        let mut segments = Vec::with_capacity(m);
        for _ in 0..m {
            let edge = r.name()?;
            let curve = r.curve2()?;
            let (t0, t1) = (r.finite()?, r.finite()?);
            segments.push(PatternSegment {
                edge,
                curve,
                t0,
                t1,
            });
        }
        loops.push(PatternLoop { outer, segments });
    }
    let n = r.count(16 + 32 + 4 + 1 + 24 + 9)?;
    let mut bend_lines = Vec::with_capacity(n);
    for _ in 0..n {
        let bend = r.name()?;
        let (start, end) = (r.point2()?, r.point2()?);
        let edges = r.names()?;
        let direction = match r.u8()? {
            0 => BendDirection::Up,
            1 => BendDirection::Down,
            _ => return Err(invalid("an unknown bend direction")),
        };
        let angle = positive(r.f64()?)?;
        if angle > core::f64::consts::PI + 1e-9 {
            return Err(invalid("a bend past half a turn"));
        }
        let radius = positive(r.f64()?)?;
        let length = positive(r.f64()?)?;
        let allowance = match r.u8()? {
            0 => Allowance::KFactor(r.finite()?),
            1 => Allowance::Length(r.finite()?),
            _ => return Err(invalid("an unknown allowance")),
        };
        bend_lines.push(BendLine {
            bend,
            start,
            end,
            edges,
            direction,
            angle,
            radius,
            length,
            allowance,
        });
    }
    r.end()?;
    Ok(FlatPattern {
        frame,
        loops,
        bend_lines,
        thickness,
        bounds,
    })
}

/// A view's projection as bytes: each piece (its source, its image and
/// stretch, its depth, visibility, overlaps, class and whether it lies on
/// a silhouette), then each placed body's silhouettes (each branch's
/// face, name, ordinal, 3D curve, stretch, pcurve and its map, and
/// tolerance; the edges silhouettes run along; the faces seen edge-on).
/// Curves a NURBS shares are written once.
pub fn encode_projection(p: &Projection) -> Vec<u8> {
    let mut w = Writer::default();
    w.out.extend_from_slice(PROJECTION_MAGIC);
    w.len(p.pieces.len());
    for piece in &p.pieces {
        match piece.source {
            Source::Edge { body, edge, name } => {
                w.u8(0);
                w.u32(body);
                w.id(edge);
                w.name(name);
            }
            Source::Silhouette {
                body,
                face,
                face_name,
                ordinal,
            } => {
                w.u8(1);
                w.u32(body);
                w.id(face);
                w.name(face_name);
                w.u32(ordinal);
            }
        }
        match &piece.image.image {
            Image::Point(q) => {
                w.u8(0);
                w.point2(*q);
            }
            Image::Curve { curve, map } => {
                w.u8(1);
                w.curve2(curve);
                match map {
                    ImageMap::Affine([a, b]) => {
                        w.u8(0);
                        w.f64(*a);
                        w.f64(*b);
                    }
                    ImageMap::Cosine { amplitude, phase } => {
                        w.u8(1);
                        w.f64(*amplitude);
                        w.f64(*phase);
                    }
                }
            }
        }
        w.f64(piece.image.range[0]);
        w.f64(piece.image.range[1]);
        w.f64(piece.depth[0]);
        w.f64(piece.depth[1]);
        match piece.visibility {
            Visibility::Visible => w.u8(0),
            Visibility::Hidden(n) => {
                w.u8(1);
                w.u32(n);
            }
            Visibility::Uncertain => w.u8(2),
        }
        w.len(piece.overlaps.len());
        for &o in &piece.overlaps {
            w.u32(o);
        }
        w.u8(match piece.class {
            Class::Sharp => 0,
            Class::Smooth => 1,
            Class::Boundary => 2,
            Class::Silhouette => 3,
            Class::Uncertain => 4,
        });
        w.u8(u8::from(piece.on_silhouette));
    }
    w.len(p.silhouettes.len());
    for s in &p.silhouettes {
        w.len(s.branches.len());
        for b in &s.branches {
            w.id(b.face);
            w.name(b.face_name);
            w.u32(b.ordinal);
            w.curve(&b.curve);
            w.f64(b.range[0]);
            w.f64(b.range[1]);
            w.curve2(&b.pcurve.0);
            w.f64(b.pcurve.1[0]);
            w.f64(b.pcurve.1[1]);
            w.f64(b.tolerance);
        }
        w.len(s.on_edges.len());
        for &e in &s.on_edges {
            w.id(e);
        }
        w.len(s.edge_on.len());
        for &f in &s.edge_on {
            w.id(f);
        }
    }
    w.out
}

/// The projection `bytes` encode, bit for bit. Fails with
/// [`Error::InvalidEncoding`] for bytes of another format or version, cut
/// short or running on, an unknown tag, a number that isn't finite where
/// a coordinate goes, an overlap naming no piece, or a curve its
/// constructor refuses.
pub fn decode_projection(bytes: &[u8]) -> Result<Projection, Error> {
    let mut r = Reader::new(bytes);
    r.magic(PROJECTION_MAGIC)?;
    let n = r.count(1 + 4 + 4 + 16 + 1 + 16 + 32 + 1 + 4 + 2)?;
    let mut pieces = Vec::with_capacity(n);
    for _ in 0..n {
        let source = match r.u8()? {
            0 => Source::Edge {
                body: r.u32()?,
                edge: r.id::<EdgeId>()?,
                name: r.name()?,
            },
            1 => Source::Silhouette {
                body: r.u32()?,
                face: r.id::<FaceId>()?,
                face_name: r.name()?,
                ordinal: r.u32()?,
            },
            _ => return Err(invalid("an unknown piece source")),
        };
        let image = match r.u8()? {
            0 => Image::Point(r.point2()?),
            1 => {
                let curve = r.curve2()?;
                let map = match r.u8()? {
                    0 => ImageMap::Affine([r.finite()?, r.finite()?]),
                    1 => ImageMap::Cosine {
                        amplitude: r.finite()?,
                        phase: r.finite()?,
                    },
                    _ => return Err(invalid("an unknown image map")),
                };
                Image::Curve { curve, map }
            }
            _ => return Err(invalid("an unknown image")),
        };
        let range = [r.finite()?, r.finite()?];
        let depth = [r.finite()?, r.finite()?];
        let visibility = match r.u8()? {
            0 => Visibility::Visible,
            1 => Visibility::Hidden(r.u32()?),
            2 => Visibility::Uncertain,
            _ => return Err(invalid("an unknown visibility")),
        };
        let m = r.count(4)?;
        let overlaps = (0..m).map(|_| r.u32()).collect::<R<Vec<_>>>()?;
        let class = match r.u8()? {
            0 => Class::Sharp,
            1 => Class::Smooth,
            2 => Class::Boundary,
            3 => Class::Silhouette,
            4 => Class::Uncertain,
            _ => return Err(invalid("an unknown piece class")),
        };
        let on_silhouette = r.flag()?;
        pieces.push(Piece {
            source,
            image: ImageCurve { image, range },
            depth,
            visibility,
            overlaps,
            class,
            on_silhouette,
        });
    }
    if pieces
        .iter()
        .flat_map(|p| &p.overlaps)
        .any(|&o| o as usize >= pieces.len())
    {
        return Err(invalid("an overlap naming no piece"));
    }
    let n = r.count(12)?;
    let mut silhouettes = Vec::with_capacity(n);
    for _ in 0..n {
        let m = r.count(4 + 16 + 4 + 1 + 16 + 1 + 16 + 8)?;
        let mut branches = Vec::with_capacity(m);
        for _ in 0..m {
            let face = r.id::<FaceId>()?;
            let face_name = r.name()?;
            let ordinal = r.u32()?;
            let curve = r.curve()?;
            let range = [r.finite()?, r.finite()?];
            let pc = r.curve2()?;
            let map = [r.finite()?, r.finite()?];
            let tolerance = r.finite()?;
            branches.push(Silhouette {
                face,
                face_name,
                ordinal,
                curve,
                range,
                pcurve: (pc, map),
                tolerance,
            });
        }
        let k = r.count(4)?;
        let on_edges = (0..k).map(|_| r.id::<EdgeId>()).collect::<R<Vec<_>>>()?;
        let k = r.count(4)?;
        let edge_on = (0..k).map(|_| r.id::<FaceId>()).collect::<R<Vec<_>>>()?;
        silhouettes.push(Silhouettes {
            branches,
            on_edges,
            edge_on,
        });
    }
    r.end()?;
    Ok(Projection {
        pieces,
        silhouettes,
    })
}

#[cfg(test)]
mod tests;
