//! Where a pipe meets an analytic surface: the field `F = f ∘ P`.
//!
//! A pipe has no polynomial implicit form (its frame normalizes), so the
//! analytic surface's implicit form `f` goes over the pipe's
//! parameterization instead: `F(s, θ) = f(P(s, θ))`, whose zero set in the
//! pipe's parameter plane is the intersection. Both are written over jets
//! (see [`crate::geom::jet`]), so over a cell of the plane interval jets
//! give certified enclosures of `F`, its gradient and its Hessian, which
//! the mean value form about the cell's middle narrows. Along a cell's
//! side, `F`'s roots are isolated by those enclosures: a stretch where it
//! has one certified sign has none, and one where its derivative along the
//! side has one sign and its ends have opposite certified signs has
//! exactly one. A root rounding can't settle (at a corner, or where `F`
//! only touches zero) is [`Failure::Uncertain`].

use super::Failure;
use super::implicit::Implicit;
use crate::geom::Point3;
use crate::geom::jet::Jet;
use crate::geom::sheet::Sheet;
use crate::interval::Interval;

/// A box of the pipe's parameter plane: `[s range, θ range]`.
pub type Cell = [[f64; 2]; 2];

/// The deepest a stretch of a side is halved while isolating roots.
const ROOT_DEPTH: u32 = 48;

/// Enclosures of `F`, `[F_s, F_θ]` and `[F_ss, F_sθ, F_θθ]` over a cell.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Enclosure {
    pub(crate) v: Interval,
    pub(crate) d: [Interval; 2],
    pub(crate) h: [Interval; 3],
}

/// A line of the parameter plane: `s` held while `θ` runs, or `θ` held
/// while `s` runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Line {
    S(f64),
    T(f64),
}

impl Line {
    /// The cell of the line over `[a, b]` of the parameter that runs.
    fn cell(self, [a, b]: [f64; 2]) -> Cell {
        match self {
            Line::S(s) => [[s, s], [a, b]],
            Line::T(t) => [[a, b], [t, t]],
        }
    }

    /// Which derivative runs along the line.
    fn along(self) -> usize {
        match self {
            Line::S(_) => 1,
            Line::T(_) => 0,
        }
    }

    /// The parameters of the point `x` along the line.
    pub(crate) fn at(self, x: f64) -> (f64, f64) {
        match self {
            Line::S(s) => (s, x),
            Line::T(t) => (x, t),
        }
    }
}

/// The narrower of two enclosures of the same value; the first if
/// rounding left them apart.
fn meet(a: Interval, b: Interval) -> Interval {
    Interval::new(a.lo().max(b.lo()), a.hi().min(b.hi())).unwrap_or(a)
}

/// True when an interval has one certified sign.
pub(crate) fn signed(x: Interval) -> bool {
    x.lo() > 0.0 || x.hi() < 0.0
}

/// What the field is the zero set of: an analytic surface's implicit form
/// over the sheet (an intersection), or the sheet's normal along a view
/// direction (a silhouette, design 326).
#[derive(Clone, Copy)]
pub(crate) enum Form<'a> {
    Implicit(&'a Implicit),
    Contour(crate::geom::Vector3),
}

/// A surface written over jets and what its field is: `F = f ∘ P`, or
/// `F = n · towards`.
pub(crate) struct Field<'a> {
    pub(crate) sheet: Sheet<'a>,
    pub(crate) form: Form<'a>,
    /// The operation's enclosures ([`crate::work::Meter::enclosures`]).
    pub(crate) table: &'a crate::geom::nurbs::memo::Enclosures,
    /// Where set, `F`'s jets over each cell computed once ([`JetMemo`]).
    pub(crate) memo: Option<&'a JetMemo>,
}

/// `F`'s interval jets by a cell's bits (plan 31.E, #608): a silhouette
/// span's F bound reads the same cells' jets again and again (`along`'s
/// box, `certified`'s, the ends' points), 55% of the race's reads. Keyed
/// by exact bits, so a hit is what the computation gives; one thread's
/// (a `RefCell`), cleared per span by its owner, and never iterated.
pub(crate) type JetMemo =
    core::cell::RefCell<std::collections::HashMap<[u64; 4], Option<Jet<Interval>>>>;

#[cfg(test)]
thread_local! {
    /// `F`'s jets computed over cells, memo hits excluded (31.E's tests).
    pub(crate) static JETS_COMPUTED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

impl Field<'_> {
    /// The implicit form, for an intersection's field.
    #[cfg(test)]
    pub(crate) fn implicit(&self) -> Option<&Implicit> {
        match self.form {
            Form::Implicit(imp) => Some(imp),
            Form::Contour(_) => None,
        }
    }

    /// The interval jets of `F` over a cell; `None` where a pipe's frame
    /// can't be certified over it, or the sheet has no normal jets.
    fn jets(&self, cell: Cell) -> Option<Jet<Interval>> {
        let Some(memo) = self.memo else {
            return self.jets_computed(cell);
        };
        let key = [cell[0][0], cell[0][1], cell[1][0], cell[1][1]].map(f64::to_bits);
        if let Some(&j) = memo.borrow().get(&key) {
            return j;
        }
        let j = self.jets_computed(cell);
        memo.borrow_mut().insert(key, j);
        j
    }

    fn jets_computed(&self, cell: Cell) -> Option<Jet<Interval>> {
        #[cfg(test)]
        JETS_COMPUTED.with(|n| n.set(n.get() + 1));
        match self.form {
            Form::Implicit(imp) => Some(imp.over(self.sheet.jet_box_in(cell, self.table)?)),
            Form::Contour(t) => {
                let n = self.sheet.normal_jet_box(cell)?;
                let t = t.to_array().map(|x| Jet::constant(Interval::point(x)));
                Some(crate::geom::jet::dot(n, t))
            }
        }
    }

    /// `F` and its derivatives at a point, in floating point: for Newton's
    /// method, never for a decision. A contour field is only made for a
    /// sheet with normal jets (`sheet_trace::trace_contour` checks).
    pub(crate) fn at(&self, s: f64, t: f64) -> Jet<f64> {
        match self.form {
            Form::Implicit(imp) => imp.over(self.sheet.jets_at(s, t)),
            Form::Contour(w) => {
                let n = self
                    .sheet
                    .normal_jets_at(s, t)
                    .expect("a contour field's sheet has normal jets");
                crate::geom::jet::dot(n, w.to_array().map(Jet::constant))
            }
        }
    }

    /// The surface's point at `(s, θ)`.
    pub(crate) fn point(&self, s: f64, t: f64) -> Point3 {
        self.sheet.point(s, t)
    }

    /// A certified enclosure of `F` at a point.
    pub(crate) fn value(&self, s: f64, t: f64) -> Option<Interval> {
        Some(self.jets([[s, s], [t, t]])?.v)
    }

    /// Certified enclosures over a cell: the jets', narrowed by the mean
    /// value form about the cell's middle, `F(c) ⊂ F(m) + ∇F(cell) (c -
    /// m)`, and by the second order form `F(m) + ∇F(m) (c - m) + ½ (c -
    /// m)ᵀ H(cell) (c - m)`, and likewise for the gradient from the
    /// Hessian.
    pub(crate) fn enclose(&self, cell: Cell) -> Option<Enclosure> {
        let j = self.jets(cell)?;
        let [[s0, s1], [t0, t1]] = cell;
        let (ms, mt) = ((s0 + s1) / 2.0, (t0 + t1) / 2.0);
        let m = self.jets([[ms, ms], [mt, mt]])?;
        let ds = Interval::new(s0, s1)? - Interval::point(ms);
        let dt = Interval::new(t0, t1)? - Interval::point(mt);
        // The mean value form, and the second order form from the
        // gradient at the middle (tight) and the Hessian over the cell.
        let half = Interval::point(0.5);
        let second = m.v
            + m.d[0] * ds
            + m.d[1] * dt
            + half
                * (j.h[0] * ds.square()
                    + Interval::point(2.0) * j.h[1] * ds * dt
                    + j.h[2] * dt.square());
        let v = meet(meet(j.v, m.v + j.d[0] * ds + j.d[1] * dt), second);
        let fs = meet(j.d[0], m.d[0] + j.h[0] * ds + j.h[1] * dt);
        let ft = meet(j.d[1], m.d[1] + j.h[1] * ds + j.h[2] * dt);
        Some(Enclosure {
            v,
            d: [fs, ft],
            h: j.h,
        })
    }

    /// The roots of `F` along `line` over `[a, b]`, each isolated and then
    /// narrowed by bisection to where rounding can't tell its sign, in
    /// order along the line.
    pub(crate) fn roots(&self, line: Line, [a, b]: [f64; 2]) -> Result<Vec<f64>, Failure> {
        let mut out = Vec::new();
        self.isolate(line, [a, b], ROOT_DEPTH, &mut out)?;
        Ok(out)
    }

    fn isolate(
        &self,
        line: Line,
        [a, b]: [f64; 2],
        depth: u32,
        out: &mut Vec<f64>,
    ) -> Result<(), Failure> {
        let split = |out: &mut Vec<f64>| -> Result<(), Failure> {
            if depth == 0 {
                return Err(Failure::Uncertain);
            }
            let m = (a + b) / 2.0;
            if m <= a || m >= b {
                return Err(Failure::Uncertain);
            }
            self.isolate(line, [a, m], depth - 1, out)?;
            self.isolate(line, [m, b], depth - 1, out)
        };
        let Some(e) = self.enclose(line.cell([a, b])) else {
            return split(out);
        };
        if signed(e.v) {
            return Ok(());
        }
        if !signed(e.d[line.along()]) {
            return split(out);
        }
        let sign = |x: f64| {
            let (s, t) = line.at(x);
            self.value(s, t)
                .filter(|v| signed(*v))
                .map(|v| v.lo() > 0.0)
        };
        match (sign(a), sign(b)) {
            (Some(fa), Some(fb)) if fa == fb => Ok(()),
            (Some(fa), Some(_)) => {
                out.push(self.narrow(line, [a, b], fa, sign));
                Ok(())
            }
            // A root at an end of the stretch: on a corner of a cell.
            _ => Err(Failure::Uncertain),
        }
    }

    /// Bisection inside a bracket whose start has sign `fa`, until the
    /// middle's sign is uncertain or the bracket can't shrink.
    fn narrow(
        &self,
        _line: Line,
        [mut a, mut b]: [f64; 2],
        fa: bool,
        sign: impl Fn(f64) -> Option<bool>,
    ) -> f64 {
        loop {
            let m = (a + b) / 2.0;
            if m <= a || m >= b {
                return m;
            }
            match sign(m) {
                Some(x) if x == fa => a = m,
                Some(_) => b = m,
                None => return m,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::pipe::tests::{R, on_plane, round_cylinder};
    use crate::geom::{Cylinder, Frame, Plane, Sphere, Surface, Vector3};
    use core::f64::consts::PI;

    fn surfaces() -> Vec<Surface> {
        let tilted = Frame::new(
            Point3::new(1.5, 0.2, 0.1),
            Vector3::new(1.0, 0.3, 0.2),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap();
        vec![
            Surface::Plane(Plane::new(tilted)),
            Surface::Sphere(Sphere::new(Frame::WORLD, 2.0).unwrap()),
            Surface::Cylinder(Cylinder::new(tilted, 0.6).unwrap()),
        ]
    }

    #[test]
    fn the_field_is_the_implicit_form_on_the_pipe() {
        for pipe in [on_plane(), round_cylinder()] {
            for s in surfaces() {
                let imp = Implicit::of(&s).unwrap();
                let f = Field {
                    sheet: Sheet::Pipe(&pipe),
                    form: Form::Implicit(&imp),
                    table: &crate::geom::nurbs::memo::NONE,
                    memo: None,
                };
                let [d0, d1] = pipe.spine().domain();
                for i in 0..=10 {
                    for j in 0..=10 {
                        let u = d0 + (d1 - d0) * f64::from(i) / 10.0;
                        let t = -PI + 2.0 * PI * f64::from(j) / 10.0;
                        let p = f.point(u, t);
                        let at = f.at(u, t);
                        let (fv, g) = imp.eval_grad(p);
                        assert!((at.v - fv).abs() <= 1e-12 * (1.0 + fv.abs()));
                        assert!(f.value(u, t).unwrap().contains(fv) || (at.v - fv).abs() < 1e-12);
                        let e = Surface::Pipe(std::sync::Arc::new(pipe.clone())).eval(u, t);
                        assert!((at.d[0] - g.dot(e.du)).abs() <= 1e-10 * (1.0 + g.length()));
                        assert!((at.d[1] - g.dot(e.dv)).abs() <= 1e-10 * (1.0 + g.length()));
                    }
                }
            }
        }
    }

    #[test]
    fn enclosures_hold_over_cells() {
        let pipe = round_cylinder();
        for s in surfaces() {
            let imp = Implicit::of(&s).unwrap();
            let f = Field {
                sheet: Sheet::Pipe(&pipe),
                form: Form::Implicit(&imp),
                table: &crate::geom::nurbs::memo::NONE,
                memo: None,
            };
            for cell in [
                [[0.0, 0.1], [-0.3, 0.1]],
                [[2.0, 2.05], [1.0, 1.4]],
                [[4.0, 4.08], [-PI, -2.5]],
            ] {
                let e = f.enclose(cell).unwrap();
                for i in 0..=8 {
                    for j in 0..=8 {
                        let u = cell[0][0] + (cell[0][1] - cell[0][0]) * f64::from(i) / 8.0;
                        let t = cell[1][0] + (cell[1][1] - cell[1][0]) * f64::from(j) / 8.0;
                        let at = f.at(u, t);
                        let slack = 1e-12 * (1.0 + at.v.abs());
                        let inside =
                            |x: Interval, v: f64| x.lo() - slack <= v && v <= x.hi() + slack;
                        assert!(inside(e.v, at.v), "{cell:?} at {u}, {t}");
                        assert!(inside(e.d[0], at.d[0]) && inside(e.d[1], at.d[1]));
                        for k in 0..3 {
                            assert!(inside(e.h[k], at.h[k]));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn roots_along_lines() {
        // The plane x = 1.5 across the pipe on the plane: along each line
        // of constant θ there is one root, where the pipe's point has
        // x = 1.5.
        let pipe = on_plane();
        let plane = Surface::Plane(Plane::new(
            Frame::new(
                Point3::new(1.5, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
        ));
        let imp = Implicit::of(&plane).unwrap();
        let f = Field {
            sheet: Sheet::Pipe(&pipe),
            form: Form::Implicit(&imp),
            table: &crate::geom::nurbs::memo::NONE,
            memo: None,
        };
        for t in [-3.0, -1.0, 0.1, 0.7, 2.9] {
            let roots = f.roots(Line::T(t), [0.0, 2.0]).unwrap();
            assert_eq!(roots.len(), 1, "{t}");
            assert!((f.point(roots[0], t).x - 1.5).abs() <= 1e-12);
        }
        // Along a line of constant s near the plane, the circle there
        // crosses it twice, or not at all.
        let s = 0.75;
        let c = pipe.spine().point(s);
        let roots = f.roots(Line::S(s), [-PI, PI]).unwrap();
        let expect = if (c.x - 1.5).abs() < R { 2 } else { 0 };
        assert_eq!(roots.len(), expect, "{c:?}");
        for r in roots {
            assert!((f.point(s, r).x - 1.5).abs() <= 1e-12);
        }
        // A root on the end of the stretch can't be settled.
        let t = 0.4;
        let at = f.roots(Line::T(t), [0.0, 2.0]).unwrap()[0];
        assert_eq!(f.roots(Line::T(t), [at, 2.0]), Err(Failure::Uncertain));
    }

    #[test]
    fn a_contour_field_is_the_normal_along_the_view() {
        use crate::geom::Torus;
        let torus = Surface::Torus(Torus::new(Frame::WORLD, 1.0, 0.3).unwrap());
        let t = Vector3::new(0.3, -0.4, 0.8);
        let f = Field {
            sheet: Sheet::of(&torus),
            form: Form::Contour(t),
            table: &crate::geom::nurbs::memo::NONE,
            memo: None,
        };
        for (u, v) in [(0.1, 0.2), (2.0, 4.0), (5.0, 1.0)] {
            let want = torus.normal(u, v).unwrap().get().dot(t);
            assert!((f.at(u, v).v - want).abs() < 1e-14);
            let e = f
                .enclose([[u - 1e-3, u + 1e-3], [v - 1e-3, v + 1e-3]])
                .unwrap();
            assert!(e.v.lo() <= want && want <= e.v.hi());
        }
        assert!(f.implicit().is_none());
    }
}
