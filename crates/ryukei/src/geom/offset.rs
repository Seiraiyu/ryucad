//! The offset surface: a surface moved along its natural normal, exact by
//! its definition.

use super::bound2::IVec3;
use super::jet::{self, JVec, Jet, Num};
use super::nurbs::memo::{Enclosures, NONE};
use super::nurbs::surface::next_id;
use super::sheet::{Sheet, extruded3, nearest};
use super::{
    Box3, Frame, Mirror, NurbsSurface, ParamFlip, Point3, Projection, Rigid, Surface, SurfaceBound,
    SurfaceEval, UnitVector3, Vector3,
};
use crate::Error;
use crate::interval::Interval;
use crate::work::Meter;
use std::sync::Arc;

/// The deepest a cell is halved while certifying an offset regular.
const MAX_DEPTH: u32 = 16;

/// The most cells certifying an offset looks at before it gives up.
const MAX_CELLS: usize = 1 << 14;

/// The most cells [`Offset::folds_over`] reads before it calls a box
/// one way: it asks of every face whose offset isn't one way certified,
/// so a spline face it can't settle mustn't cost a full survey (a
/// seeded body's took 131,072 cells and 229 s, ryukei 31.D). The faces
/// that fold show it within a thousand: an elliptic prism's in 30, a
/// spline ellipsoid's in 802.
const MIXED_CELLS: usize = 1 << 12;

/// The most cells a fold's survey ([`Want::Survey`]) or a part's
/// certificate ([`Want::Part`]) reads. The most read by any that builds is 19,456, a spline
/// ellipsoid's, both ways; `global_offsets` 10,592, the fold census 378
/// (ryukei 31.D). Out of cells, a face's folds aren't traced and it is
/// left whole, and a part fails `Degenerate`.
const FOLD_CELLS: usize = 1 << 15;

/// Which certificate [`Offset::certify`] runs (design 1448). `Plain` is
/// 17.A's, but for cells touching a pole. `Centred` runs only where
/// `Plain` ran out of cells or depth, so that every offset `Plain`
/// certifies keeps its cells and bits: where 17.A's test can't tell a
/// cell, it also tries the centred forms ([`pole::centred`],
/// [`pole::centred_pole`]), which decide regular too, with up to
/// [`CENTRED_CELLS`] cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pass {
    Plain,
    Centred,
}

/// Why certifying stopped short of a way.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop {
    /// Two ways, or (for [`Offset::new`]) one that isn't regular: a fold.
    Fold,
    /// Out of cells or depth, at the cell given, or no cell certified.
    Unsettled(Option<Cell>),
    /// The operation was cancelled or is out of work ([`Watch`]).
    Halted,
}

/// The meter a certificate looks at before each cell (ryukei 38.E): with
/// none, a cell takes a fifth of a millisecond on a spline and a
/// certificate reads thousands, so neither a cancel nor a budget stopped
/// one (`global_offset_props`' seed 36 ran 94 s past its deadline).
#[derive(Clone, Copy)]
pub(crate) struct Watch<'a, 'w> {
    meter: &'a Meter<'w>,
    /// Whether cells are charged, or only the cancel is looked at.
    charged: bool,
}

impl<'a, 'w> Watch<'a, 'w> {
    /// Each enclosure charged as its sheet costs ([`Sheet::cost`]).
    pub(crate) fn charging(meter: &'a Meter<'w>) -> Self {
        Self {
            meter,
            charged: true,
        }
    }

    /// The cancel only.
    pub(crate) fn polling(meter: &'a Meter<'w>) -> Self {
        Self {
            meter,
            charged: false,
        }
    }

    /// No meter: a unit test's.
    #[cfg(test)]
    pub(crate) fn of_a_test() -> Watch<'static, 'static> {
        // unmetered: a unit test
        Watch::polling(Box::leak(Box::new(Meter::free())))
    }

    fn look(&self, units: u64) -> Result<(), Stop> {
        if self.charged {
            self.meter.charge(units)
        } else {
            self.meter.poll()
        }
        .map_err(|_| Stop::Halted)
    }
}

/// What [`Offset::certify`] asks of the cells.
#[derive(Clone, Copy)]
enum Want<'a> {
    /// One way over every cell; regular only unless `any`.
    One { any: bool },
    /// The way `way` up to the folds: a cell certified another way lies
    /// past a fold, outside every face the offset carries, and is
    /// skipped; one unsettled at the last depth is taken where it meets
    /// a fold's tube.
    Part { way: Turn, folds: &'a [fold::Fold] },
    /// Every cell read, the ones unsettled at the last depth gathered:
    /// the seeds of [`fold::trace`].
    Survey,
    /// Whether any two cells are certified two ways: [`Stop::Fold`] at
    /// the first that is, read as [`Want::Survey`] up to there, at most
    /// [`MIXED_CELLS`] cells ([`Offset::folds_over`]).
    Mixed,
}

/// What [`Offset::certify`] found.
struct Read {
    bounds: Box3,
    way: Turn,
    /// Cells unsettled at the last depth ([`Want::Survey`] only).
    unsettled: Vec<Cell>,
    /// Whether cells were certified two ways ([`Want::Survey`] only).
    mixed: bool,
}

/// The most cells the second pass looks at: near the focal surface the
/// centred form settles cells about the cancellation's size, and a
/// spline torus 7 % from its core circle took more than `1 << 14`
/// (plan 29.B: its shell grown past the cavity). Decided, question 2038:
/// `1 << 17`, in the second pass only.
const CENTRED_CELLS: usize = 1 << 17;

/// How many times [`Offset::jet_box`] halves a part of a box.
const ENCLOSE_DEPTH: u32 = 6;

/// The most a part's bounds may let the normal turn across it, in
/// radians, before [`Offset::derivative_bound`] halves it.
const BOUND_TURN: f64 = 1.0;

/// How many times [`Offset::derivative_bound`] halves a part.
const BOUND_DEPTH: u32 = 2;

/// A box of parameters.
type Cell = [[f64; 2]; 2];

/// `O(u, v) = S(u, v) + d N(u, v)` over a box of its base's parameters,
/// `N` the base's natural unit normal.
///
/// The base is a NURBS, an extrusion, a revolution or a sweep: the
/// analytic surfaces and pipes offset to their own kinds ([`Surface::offset`]), and
/// an offset of an offset is one offset by the distances' sum. The offset
/// keeps its base's parameters, so a pcurve on the base is one on the
/// offset, and the normal lines of both are the same lines. An offset is
/// built only where it is regular, certified over its whole box (see
/// [`Offset::new`]): then its natural normal, along `O_u × O_v`, is its
/// base's.
#[derive(Clone)]
pub struct Offset {
    base: Surface,
    distance: f64,
    domain: Cell,
    /// How the offset lies against its base's focal surface (design
    /// 484): regular for every offset but the global offset's envelope's.
    turn: Turn,
    /// The base's own cells cut to the box: certifying, bounds and
    /// searches start from them.
    cells: Vec<Cell>,
    /// The base's smooth poles on rows the box reaches (design 1448):
    /// their cells are read by the pole form.
    poles: Arc<[pole::Pole]>,
    bounds: Box3,
    /// The folds its box crosses, where its way holds only on one side
    /// of them ([`Offset::part_new`], ryukei 31.D); empty for every other
    /// offset.
    folds: Arc<[fold::Fold]>,
    /// Tells offsets apart in an operation's table
    /// ([`super::nurbs::memo`]); clones share it. Nothing about an offset
    /// changes once its constructor has given it.
    id: u64,
}

impl core::fmt::Debug for Offset {
    // As derived before the id: the same text, which the goldens read.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Offset")
            .field("base", &self.base)
            .field("distance", &self.distance)
            .field("domain", &self.domain)
            .field("turn", &self.turn)
            .field("cells", &self.cells)
            .field("poles", &self.poles)
            .field("bounds", &self.bounds)
            .field("folds", &self.folds)
            .finish()
    }
}

impl PartialEq for Offset {
    fn eq(&self, o: &Self) -> bool {
        (&self.base, self.distance, self.domain, self.turn)
            == (&o.base, o.distance, o.domain, o.turn)
    }
}

/// How an offset lies against its base's focal surface over a cell, by
/// the signs of the principal factors `1 - d κ₁` and `1 - d κ₂`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    /// Both positive: regular, its normal its base's.
    Regular,
    /// Both negative: past the focal surface of both curvatures, like a
    /// sphere past its centre; its normal still its base's.
    Inverted,
    /// One negative: like a cylinder past its axis; its normal turned.
    Turned,
}

#[cfg(test)]
thread_local! {
    /// The second pass's centred tries and the cells they certified, on
    /// this thread since [`reset_centred_counts`].
    static CENTRED: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

#[cfg(test)]
fn count_centred(certified: bool) {
    CENTRED.with(|c| {
        let (t, k) = c.get();
        c.set((t + 1, k + usize::from(certified)));
    });
}

#[cfg(test)]
fn reset_centred_counts() {
    CENTRED.with(|c| c.set((0, 0)));
}

#[cfg(test)]
fn centred_counts() -> (usize, usize) {
    CENTRED.with(|c| c.get())
}

/// A surface in a cell's frame, for that cell's enclosures.
enum Moved<'a> {
    /// A spline where it stands, and its move: only the patches a cell
    /// reaches are moved ([`NurbsSurface::jet3_box_moved`]).
    Patches(&'a NurbsSurface, Rigid),
    /// Any other surface, moved whole.
    Whole(Surface),
}

impl<'a> Moved<'a> {
    fn of(s: &'a Surface, r: Rigid) -> Self {
        match s {
            Surface::Nurbs(n) => Self::Patches(n, r),
            // A sweep's frame is moved with it, not sampled again per cell.
            Surface::Sweep(w) => Self::Whole(Surface::Sweep(Arc::new(w.moved(&r)))),
            s => Self::Whole(s.transformed(&r)),
        }
    }

    /// [`Sheet::jet3_box`].
    fn jet3_box(&self, cell: Cell) -> Option<[IVec3; 10]> {
        match self {
            Self::Patches(n, r) => Some(n.jet3_box_moved(cell, r)),
            Self::Whole(s) => Sheet::of(s).jet3_box(cell),
        }
    }

    /// [`Sheet::jets3_at`].
    fn jets3_at(&self, u: f64, v: f64) -> Option<[[f64; 3]; 10]> {
        match self {
            Self::Patches(n, r) => Some(n.jet3_moved(u, v, r).map(Vector3::to_array)),
            Self::Whole(s) => Sheet::of(s).jets3_at(u, v),
        }
    }
}

/// The base's smooth poles on rows the box `domain` reaches.
fn poles_within(base: &Surface, domain: Cell) -> Arc<[pole::Pole]> {
    pole::poles(base)
        .into_iter()
        .filter(|p| p.local(domain)[1].contains(&p.at))
        .collect()
}

/// What [`turn_over`] finds over a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Over {
    /// One sign over the whole cell, certified.
    Is(Turn),
    /// Rounding can't tell: halve the cell.
    Unsure,
}

/// The parts of `[c0, c1]`, moved by whole periods where the direction
/// has one, that lie within `[a, b]`; where `[a, b]` is a single value (a
/// parameter line), the cells holding it.
pub(super) fn cut([c0, c1]: [f64; 2], [a, b]: [f64; 2], period: Option<f64>) -> Vec<[f64; 2]> {
    let shifts: Vec<f64> = match period {
        Some(p) => {
            let lo = ((a - c1) / p).floor() as i64;
            let hi = ((b - c0) / p).ceil() as i64;
            (lo..=hi).map(|k| k as f64 * p).collect()
        }
        None => vec![0.0],
    };
    shifts
        .into_iter()
        .map(|k| [(c0 + k).max(a), (c1 + k).min(b)])
        .filter(|r| r[0] < r[1] || (a == b && r[0] == r[1]))
        .collect()
}

/// Whether [`cut`] gives anything for `[c0, c1]` against `[a, b]`: the
/// same shifts and the same test, without building the parts.
fn meets([c0, c1]: [f64; 2], [a, b]: [f64; 2], period: Option<f64>) -> bool {
    let hit = |k: f64| {
        let (lo, hi) = ((c0 + k).max(a), (c1 + k).min(b));
        lo < hi || (a == b && lo == hi)
    };
    match period {
        Some(p) => {
            let lo = ((a - c1) / p).floor() as i64;
            let hi = ((b - c0) / p).ceil() as i64;
            (lo..=hi).any(|k| hit(k as f64 * p))
        }
        None => hit(0.0),
    }
}

/// The offset's point as jets from its base's derivatives up to third
/// order (by [`super::nurbs::third::ORDERS`]): `S_u` and `S_v` are jets
/// of their own, whose derivatives are the base's second and third, so
/// `N = (S_u × S_v) / |S_u × S_v|` comes out with its first and second
/// derivatives. `None` where `S_u × S_v` may vanish.
pub(crate) fn offset_jets<T: Num>(d: [[T; 3]; 10], distance: f64) -> Option<JVec<T>> {
    let n = unit_normal(&d)?;
    Some(moved_along(&d, n, distance))
}

/// The point's jets, from its derivatives, moved `distance` along `n`.
fn moved_along<T: Num>(d: &[[T; 3]; 10], n: JVec<T>, distance: f64) -> JVec<T> {
    let p: JVec<T> = core::array::from_fn(|k| Jet {
        v: d[0][k],
        d: [d[1][k], d[2][k]],
        h: [d[3][k], d[4][k], d[5][k]],
    });
    jet::add(p, n.map(|j| j.scale(distance)))
}

/// `N` and its derivatives; `None` where `S_u × S_v` may vanish. It reads
/// no point, so an extrusion's doesn't depend on `v`.
fn unit_normal<T: Num>(d: &[[T; 3]; 10]) -> Option<JVec<T>> {
    let su: JVec<T> = core::array::from_fn(|k| Jet {
        v: d[1][k],
        d: [d[3][k], d[4][k]],
        h: [d[6][k], d[7][k], d[8][k]],
    });
    let sv: JVec<T> = core::array::from_fn(|k| Jet {
        v: d[2][k],
        d: [d[4][k], d[5][k]],
        h: [d[7][k], d[8][k], d[9][k]],
    });
    jet::unit(jet::cross(su, sv))
}

fn idot(a: IVec3, b: IVec3) -> Interval {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn icross(a: IVec3, b: IVec3) -> IVec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// How the offset by `distance` lies over a cell, from the base's
/// derivative enclosures there.
///
/// With `κ₁`, `κ₂` the principal curvatures against the natural normal
/// (`N_u = -A S_u`, `A` the shape operator), `O_u × O_v = (1 - d κ₁)(1 -
/// d κ₂) (S_u × S_v)`. Regular, both factors positive, is decided as it
/// always was, so a regular offset's cells and bounds keep their bits:
/// from the fundamental forms (`E`, `F`, `G`; `L'`, `M'`, `N'` against
/// `W = S_u × S_v`, unnormalized; `a = |W|²`), with `T = E N' - 2 F
/// M' + G L'`, the product of the factors times `a²` is `a² - d T √a +
/// d² (L' N' - M'²)` and their sum times `a √a` is `2 a √a - d T`,
/// both positive beyond a margin far above the rounding of the moved
/// control points.
///
/// Past the focal surface that expanded product cancels: its terms grow
/// with `d²` while it doesn't. The factors are the eigenvalues of `I⁻¹
/// (I - d II)` (`I`, `II` the forms' matrices, `II` against the unit
/// normal), so by Sylvester's law of inertia, `I` being positive
/// definite, their signs are those of the symmetric `M = √a I - d II'`'s
/// eigenvalues: `det M < 0` is one negative (turned), `det M > 0` with
/// `M₁₁ < 0` both (inverted). Each entry of `M` is one difference, so it
/// certifies where the expanded form can't.
fn turn_over(d: &[IVec3; 10], distance: f64, pass: Pass) -> Over {
    let (su, sv) = (d[1], d[2]);
    let w = icross(su, sv);
    let a = idot(w, w);
    if a.lo() <= 0.0 {
        return Over::Unsure;
    }
    let Some(root) = a.sqrt() else {
        return Over::Unsure;
    };
    let (e, f, g) = (idot(su, su), idot(su, sv), idot(sv, sv));
    let (l, m, n) = (idot(d[3], w), idot(d[4], w), idot(d[5], w));
    decide(a, root, e, f, g, l, m, n, distance, pass)
}

/// [`turn_over`]'s decision from the forms: `I = (e, f, g)` with `a =
/// det I`, `II'` = `(l, m, n)` against a normal of length `√a`. The pole
/// form ([`pole::turn_over_pole`]) gives it the same forms read from
/// `(T, S_v)`, which are congruent. The second pass ([`Pass::Centred`])
/// also takes `M`'s own regular verdict, `det M > 0` with `M₁₁ > 0`
/// beyond its margins: near the focal surface the expanded product
/// cancels where `M`'s entries, each one difference, don't.
#[allow(clippy::too_many_arguments)]
fn decide(
    a: Interval,
    root: Interval,
    e: Interval,
    f: Interval,
    g: Interval,
    l: Interval,
    m: Interval,
    n: Interval,
    distance: f64,
    pass: Pass,
) -> Over {
    let k = Interval::point(distance);
    let t = e * n - Interval::point(2.0) * f * m + g * l;
    let product = a * a - k * t * root + k * k * (l * n - m * m);
    let sum = Interval::point(2.0) * a * root - k * t;
    // A margin far above the rounding of the moved control points.
    let scale = a.hi() * a.hi();
    if product.lo() > 1e-9 * scale && sum.lo() > 1e-9 * a.hi() * root.hi() {
        return Over::Is(Turn::Regular);
    }
    let (m11, m12, m22) = (root * e - k * l, root * f - k * m, root * g - k * n);
    let size = |x: Interval| x.lo().abs().max(x.hi().abs());
    let det = m11 * m22 - m12 * m12;
    let det_margin = 1e-9 * (size(m11) * size(m22) + size(m12) * size(m12));
    let m11_margin = 1e-9 * (size(root * e) + size(k * l));
    if det.hi() < -det_margin {
        Over::Is(Turn::Turned)
    } else if det.lo() > det_margin && m11.hi() < -m11_margin {
        Over::Is(Turn::Inverted)
    } else if pass == Pass::Centred && det.lo() > det_margin && m11.lo() > m11_margin {
        Over::Is(Turn::Regular)
    } else {
        Over::Unsure
    }
}

impl Offset {
    /// This offset's id, shared by its clones alone.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// The offset of `base` by `distance` along its natural normal over
    /// `domain`, a box of the base's parameters (cut to its domain; a
    /// periodic direction may run past its end and wraps).
    ///
    /// An offset of an offset is one offset of the first's base by the
    /// distances' sum, over the boxes' overlap. Fails with `NonFinite`,
    /// or `Degenerate`: for a base that is analytic or a pipe (use
    /// [`Surface::offset`]), an empty box, or an offset that can't be
    /// certified regular over the box. That is checked over the base's
    /// own cells cut to the box (Bézier patches, curve pieces, eighths of
    /// a turn, a sweep's profile pieces against its frame's stretches),
    /// halved across the longer side up to 16 times,
    /// at most 16,384 cells, in interval arithmetic: the base's normal is
    /// defined (no pole, no fold) and `1 - d κ` is positive for both
    /// principal curvatures, so the offset never folds or turns inside
    /// out.
    pub fn new(base: Surface, distance: f64, domain: Cell) -> Result<Self, Error> {
        // unmetered: a public constructor takes no meter.
        let free = Meter::free();
        Self::regular_in(base, distance, domain, Watch::polling(&free))
    }

    /// [`Offset::new`], but also where the offset passes its base's focal
    /// surface over the whole box (design 484): both principal factors
    /// negative, or one, of one sign over every cell. Its parameters are
    /// still its base's; where one factor is negative it is
    /// [`Offset::turned`]. A box where the signs change folds in part,
    /// and fails `Degenerate` as in [`Offset::new`].
    pub(crate) fn inverted_new(base: Surface, distance: f64, domain: Cell) -> Result<Self, Error> {
        // unmetered: readers of a stored offset take no meter.
        Self::inverted_in(base, distance, domain, Watch::polling(&Meter::free()))
    }

    /// [`Offset::inverted_new`] under `watch`. Halted, it fails, and the
    /// meter says why.
    pub(crate) fn inverted_in(
        base: Surface,
        distance: f64,
        domain: Cell,
        watch: Watch,
    ) -> Result<Self, Error> {
        Self::build(base, distance, domain, true, watch)
    }

    /// [`Offset::new`] under `watch`.
    pub(crate) fn regular_in(
        base: Surface,
        distance: f64,
        domain: Cell,
        watch: Watch,
    ) -> Result<Self, Error> {
        Self::build(base, distance, domain, false, watch)
    }

    /// [`Offset::new`] (`any` false: regular only) or
    /// [`Offset::inverted_new`] (`any` true).
    fn build(
        base: Surface,
        distance: f64,
        domain: Cell,
        any: bool,
        watch: Watch,
    ) -> Result<Self, Error> {
        if !distance.is_finite() || domain.iter().flatten().any(|x| x.is_nan()) {
            return Err(Error::NonFinite);
        }
        if let Surface::Offset(o) = &base {
            let cut: Cell = core::array::from_fn(|k| {
                [
                    domain[k][0].max(o.domain[k][0]),
                    domain[k][1].min(o.domain[k][1]),
                ]
            });
            // Along a turned offset's normal is against its base's.
            let sum = if o.turned() {
                o.distance - distance
            } else {
                o.distance + distance
            };
            let out = Self::build(o.base.clone(), sum, cut, true, watch)?;
            // Regular against the first offset is the first's own turn
            // against the base: the factors multiply.
            if !any && out.turn() != o.turn() {
                return Err(Error::Degenerate);
            }
            return Ok(out);
        }
        let s = Self::cut_to(base, distance, domain)?;
        let want = Want::One { any };
        let read = match s.certify(want, Pass::Plain, None, watch) {
            Ok(x) => x,
            // The second pass reads first the way down to the cell where
            // the first stopped: where it can't settle that either, it
            // stops there at once. A certificate doesn't depend on the
            // order its cells are read in (one way, bounds by min and
            // max), and the first pass's order is its own.
            Err(Stop::Unsettled(at)) => s
                .certify(want, Pass::Centred, at, watch)
                .map_err(|_| Error::Degenerate)?,
            Err(Stop::Fold | Stop::Halted) => return Err(Error::Degenerate),
        };
        if !any && read.way != Turn::Regular {
            return Err(Error::Degenerate);
        }
        Ok(s.finished(read))
    }

    /// The base's cells cut to `domain`, its poles, no way yet:
    /// [`Offset::build`] before it certifies.
    fn cut_to(base: Surface, distance: f64, domain: Cell) -> Result<Self, Error> {
        if !matches!(
            base,
            Surface::Nurbs(_)
                | Surface::Extrusion(_)
                | Surface::Revolution(_)
                | Surface::Sweep(_)
                | Surface::Bent(_)
        ) {
            return Err(Error::Degenerate);
        }
        let whole = base.domain();
        let (pu, pv) = base.periods();
        let periods = [pu, pv];
        let mut domain = domain;
        for k in 0..2 {
            let [a, b] = domain[k];
            domain[k] = match periods[k] {
                Some(p) if b - a >= p => whole[k],
                Some(p) => {
                    let a0 = whole[k][0] + (a - whole[k][0]).rem_euclid(p);
                    [a0, a0 + (b - a)]
                }
                None => [a.max(whole[k][0]), b.min(whole[k][1])],
            };
            if domain[k][0] >= domain[k][1] || domain[k].iter().any(|x| x.is_nan()) {
                return Err(Error::Degenerate);
            }
        }
        let near = crate::tol::size_box();
        let mut cells = Vec::new();
        for c in crate::intersect::cells::cells(&base, &near) {
            let us = cut(c[0], domain[0], periods[0]);
            let vs = cut(c[1], domain[1], periods[1]);
            for &u in &us {
                for &v in &vs {
                    if u[0] < u[1] && v[0] < v[1] {
                        cells.push([u, v]);
                    }
                }
            }
        }
        cells.sort_by(|a, b| {
            a.iter()
                .flatten()
                .zip(b.iter().flatten())
                .map(|(x, y)| x.total_cmp(y))
                .find(|o| o.is_ne())
                .unwrap_or(core::cmp::Ordering::Equal)
        });
        cells.dedup();
        if cells.is_empty() {
            return Err(Error::Degenerate);
        }
        let poles = poles_within(&base, domain);
        Ok(Self {
            base,
            distance,
            domain,
            turn: Turn::Regular,
            cells,
            poles,
            bounds: crate::tol::size_box(),
            folds: Arc::from([]),
            id: next_id(),
        })
    }

    /// The offset with its way and bounds as certified.
    fn finished(self, read: Read) -> Self {
        let (bounds, distance) = (read.bounds, self.distance);
        let mut s = self;
        s.turn = read.way;
        // The cells' enclosures, each cut to its base's grown by `|d|`
        // ([`Offset::jet_box`]); the certificate's where one can't be had.
        let b = match s.cells_box() {
            Some(b) => b.grow(1e-12 * (1.0 + b.max().to_vector().length())),
            None => bounds,
        };
        // Within its base's box grown by `|d|`, by definition (#599).
        s.bounds = clip(&b, &s.base.bounds().grow(distance.abs() * (1.0 + 1e-12)));
        s
    }

    /// The offset over `domain`, unchecked: the base's cells cut to the
    /// box, its poles, no way yet. `Degenerate` where [`Offset::build`]
    /// would refuse before certifying.
    fn prepared(base: Surface, distance: f64, domain: Cell) -> Result<Self, Error> {
        // `build` with a certificate that can't fail reads the same
        // cells: a survey, kept for its box.
        if !distance.is_finite() || domain.iter().flatten().any(|x| x.is_nan()) {
            return Err(Error::NonFinite);
        }
        Self::cut_to(base, distance, domain)
    }

    /// The offset of `base` by `distance` over `domain` with the way
    /// `way` up to its folds (ryukei 31.D, #1720): where the box crosses
    /// the focal surface, the cells past a fold are another way, and the
    /// faces this offset carries lie on `way`'s side. The folds are
    /// traced from the cells the certificate leaves unsettled
    /// ([`fold::trace`]); every cell is then certified `way` or another
    /// way, or meets a fold's tube at the last depth. Where the box
    /// doesn't fold, it is [`Offset::inverted_new`] and must be `way`.
    /// `Degenerate` where it can't be certified so, or a base an
    /// offset's offset (whose sum [`Offset::inverted_new`] reads).
    pub(crate) fn part_new(
        base: Surface,
        distance: f64,
        domain: Cell,
        way: Turn,
        watch: Watch,
    ) -> Result<Self, Error> {
        match Self::build(base.clone(), distance, domain, true, watch) {
            Ok(o) if o.turn == way => return Ok(o),
            Ok(_) => return Err(Error::Degenerate),
            Err(Error::NonFinite) => return Err(Error::NonFinite),
            Err(_) => {}
        }
        if matches!(base, Surface::Offset(_)) {
            return Err(Error::Degenerate);
        }
        let mut s = Self::prepared(base, distance, domain)?;
        let survey = s
            .certify(Want::Survey, Pass::Centred, None, watch)
            .map_err(|_| Error::Degenerate)?;
        if !survey.mixed && survey.unsettled.is_empty() {
            return Err(Error::Degenerate);
        }
        let folds = fold::trace(
            &s.base,
            s.distance,
            s.domain,
            &survey.unsettled,
            watch.meter,
        )?;
        if folds.is_empty() {
            return Err(Error::Degenerate);
        }
        let want = Want::Part { way, folds: &folds };
        let read = s
            .certify(want, Pass::Centred, None, watch)
            .map_err(|_| Error::Degenerate)?;
        s.folds = folds.into();
        Ok(s.finished(read))
    }

    /// The folds of `base` offset by `distance` over `domain`, as
    /// [`Offset::part_new`] traces them (none where the box doesn't
    /// fold), and the curves beside them on their regular side where the
    /// least principal factor is `level` ([`fold::trace_beside`]).
    pub(crate) fn trace_folds_beside(
        base: Surface,
        distance: f64,
        domain: Cell,
        level: f64,
        watch: Watch,
    ) -> Result<(Vec<fold::Fold>, Vec<fold::Fold>), Error> {
        let s = Self::prepared(base, distance, domain)?;
        let survey = s
            .certify(Want::Survey, Pass::Centred, None, watch)
            .map_err(|_| Error::Degenerate)?;
        if !survey.mixed && survey.unsettled.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let folds = fold::trace(
            &s.base,
            s.distance,
            s.domain,
            &survey.unsettled,
            watch.meter,
        )?;
        let beside = fold::trace_beside(
            &s.base,
            s.distance,
            s.domain,
            &survey.unsettled,
            level,
            watch.meter,
        )?;
        Ok((folds, beside))
    }

    /// The folds the offset's box crosses, past which its way doesn't
    /// hold (only [`Offset::part_new`] makes offsets with any).
    #[cfg(test)]
    pub(crate) fn folds(&self) -> &[fold::Fold] {
        &self.folds
    }

    /// Whether the offset's box crosses a fold ([`Offset::folds`]).
    pub fn has_folds(&self) -> bool {
        !self.folds.is_empty()
    }

    /// Whether `base` offset by `distance` over `domain` folds in part:
    /// certified two ways over its cells, within [`MIXED_CELLS`]. Ask only
    /// where [`Offset::inverted_new`] failed.
    pub(crate) fn folds_over(base: &Surface, distance: f64, domain: Cell, watch: Watch) -> bool {
        let Ok(s) = Self::prepared(base.clone(), distance, domain) else {
            return false;
        };
        // Cells read up to the second way: a cell left unsettled where the
        // ways change would stop a one-way certificate before it saw it.
        // Out of cells, the box is called one way, and its face is left
        // whole (refused as before 31.D).
        matches!(
            s.certify(Want::Mixed, Pass::Centred, None, watch),
            Err(Stop::Fold)
        )
    }

    pub fn base(&self) -> &Surface {
        &self.base
    }

    pub fn distance(&self) -> f64 {
        self.distance
    }

    /// Whether the offset's natural normal is its base's turned over: it
    /// passed the focal surface of one principal curvature (design 484).
    /// Only the global offset's envelope makes such offsets.
    pub fn turned(&self) -> bool {
        self.turn == Turn::Turned
    }

    /// How the offset lies against its base's focal surface, one way over
    /// its whole box, as certified.
    pub(crate) fn turn(&self) -> Turn {
        self.turn
    }

    /// Whether the offset passes its base's focal surface (inverted or
    /// turned): only [`Offset::inverted_new`] makes these.
    pub fn passes_focal(&self) -> bool {
        self.turn != Turn::Regular
    }

    /// The box of the base's parameters the offset is over.
    pub fn domain(&self) -> Cell {
        self.domain
    }

    pub(crate) fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// Certifies the offset one way over its box, regular, inverted or
    /// turned ([`Turn`]), and returns the box its cells' enclosures fill
    /// with that way. A cell whose way differs from another's folds:
    /// [`Stop::Fold`]; so is any way but regular unless `any`. Out of
    /// cells or depth, or with no cell certified, it is
    /// [`Stop::Unsettled`], and [`Offset::build`] runs the second pass.
    /// The cells holding `first`, if any, are read first. `watch` is
    /// looked at before every cell, which costs two enclosures of the base
    /// (its box along the axes and turned to its middle), and two more
    /// where the centred form is tried ([`Stop::Halted`]).
    fn certify(
        &self,
        want: Want,
        pass: Pass,
        first: Option<Cell>,
        watch: Watch,
    ) -> Result<Read, Stop> {
        let cap = match (want, pass) {
            (Want::One { .. }, Pass::Plain) => MAX_CELLS,
            (Want::Mixed, _) => MIXED_CELLS,
            (Want::Survey | Want::Part { .. }, _) => FOLD_CELLS,
            _ => CENTRED_CELLS,
        };
        let mut unsettled: Vec<Cell> = Vec::new();
        let mut mixed = false;
        let periods = {
            let (pu, pv) = self.base.periods();
            [pu, pv]
        };
        let sheet = Sheet::of(&self.base);
        let cost = 2 * sheet.cost();
        let mut stack: Vec<(Cell, u32)> = self.cells.iter().map(|&c| (c, 0)).collect();
        // The stack is read from its end.
        let holds = |c: &Cell, f: &Cell| (0..2).all(|k| c[k][0] <= f[k][0] && f[k][1] <= c[k][1]);
        if let Some(f) = first
            && let Some(i) = stack.iter().position(|(c, _)| holds(c, &f))
        {
            let c = stack.remove(i);
            stack.push(c);
        }
        let mut seen = 0usize;
        let mut bounds: Option<Box3> = None;
        let mut way: Option<Turn> = None;
        while let Some((cell, depth)) = stack.pop() {
            seen += 1;
            if seen > cap {
                return Err(Stop::Unsettled(Some(cell)));
            }
            watch.look(cost)?;
            let pole = self.poles.iter().find(|p| p.touches(cell));
            let d = match pole {
                // Halving reads `H`'s derivatives here: `S_u` vanishes.
                Some(p) => self.pole_box(p, cell),
                None => sheet.jet3_box(cell),
            };
            // The pole whose terms give the cell's jets: the one it
            // touches, or the one whose centred form certified it.
            let mut by = pole;
            let read = match pole {
                Some(p) => d.as_ref().map(|h| {
                    pole::turn_over_pole(h, p.t_over(cell), p.sign, p.along(self.distance), pass)
                }),
                None => {
                    let plain = self
                        .local_box(cell)
                        .map(|d| turn_over(&d, self.distance, pass));
                    match plain {
                        Some(Over::Is(t)) => Some(Over::Is(t)),
                        _ if pass == Pass::Centred => {
                            watch.look(cost)?;
                            let o = match self.centred_pole(cell) {
                                Some((o, p)) => {
                                    by = Some(p);
                                    Some(o)
                                }
                                None => self.centred(cell),
                            };
                            #[cfg(test)]
                            count_centred(o.is_some());
                            o.or(plain)
                        }
                        _ => plain,
                    }
                }
            };
            let jets = |by: Option<&pole::Pole>| match by {
                Some(p) => self.pole_jets_over(p, cell),
                None => d.and_then(|d| offset_jets(d, self.distance)),
            };
            if let Some(Over::Is(t)) = read {
                // Whether the cell's way is the one sought (a part's
                // skipped cells still bound the offset over its box).
                let take = match want {
                    // A fold, or (for [`Offset::new`]) not regular.
                    Want::One { any } => {
                        if way.is_some_and(|w| w != t) || (!any && t != Turn::Regular) {
                            return Err(Stop::Fold);
                        }
                        true
                    }
                    Want::Part { way: w, .. } => t == w,
                    Want::Survey => {
                        mixed |= way.is_some_and(|w| w != t);
                        way.is_none()
                    }
                    Want::Mixed => {
                        if way.is_some_and(|w| w != t) {
                            return Err(Stop::Fold);
                        }
                        way.is_none()
                    }
                };
                if let Some(q) = jets(by) {
                    if take {
                        way = Some(t);
                    }
                    let b = point_box(&q);
                    bounds = Some(bounds.map_or(b, |o| o.union(&b)));
                    continue;
                }
            }
            if depth == MAX_DEPTH {
                let fold_cell = match want {
                    Want::One { .. } => false,
                    Want::Part { folds, .. } => {
                        fold::near(folds, cell, &periods)
                            || fold::settles(&self.base, self.distance, self.domain, folds, cell)
                    }
                    Want::Survey => {
                        unsettled.push(cell);
                        true
                    }
                    Want::Mixed => true,
                };
                if !fold_cell {
                    return Err(Stop::Unsettled(Some(cell)));
                }
                // On a fold the way isn't one: the point is still bounded.
                match jets(pole) {
                    Some(q) => {
                        let b = point_box(&q);
                        bounds = Some(bounds.map_or(b, |o| o.union(&b)));
                    }
                    None if matches!(want, Want::Survey | Want::Mixed) => {}
                    None => return Err(Stop::Unsettled(Some(cell))),
                }
                continue;
            }
            // Halve across the longer side in model space; never along a
            // direction the curvatures don't depend on.
            let speed = |k: usize| match pole {
                Some(p) if p.swap => 1 - k,
                _ => k,
            };
            let len = |k: usize| {
                if self.invariant() == Some(k) {
                    return 0.0;
                }
                let w = cell[k][1] - cell[k][0];
                d.as_ref().map_or(w, |d| {
                    let v = d[1 + speed(k)];
                    w * crate::math::sqrt(idot(v, v).hi())
                })
            };
            let k = usize::from(len(1) > len(0) || len(0).is_nan());
            let m = (cell[k][0] + cell[k][1]) / 2.0;
            let (mut a, mut b) = (cell, cell);
            a[k][1] = m;
            b[k][0] = m;
            // Towards `first` first: `b` is read before `a` unless only
            // `a` holds it.
            if first.is_some_and(|f| holds(&a, &f) && !holds(&b, &f)) {
                stack.push((b, depth + 1));
                stack.push((a, depth + 1));
            } else {
                stack.push((a, depth + 1));
                stack.push((b, depth + 1));
            }
        }
        let b = bounds.ok_or(Stop::Unsettled(None))?;
        let way = match want {
            Want::Part { way: w, .. } => w,
            Want::Survey | Want::Mixed => way.unwrap_or(Turn::Regular),
            Want::One { .. } => way.ok_or(Stop::Unsettled(None))?,
        };
        Ok(Read {
            bounds: b.grow(1e-12 * (1.0 + b.max().to_vector().length())),
            way,
            unsettled,
            mixed,
        })
    }

    /// `H`'s derivative enclosures over a cell of a pole, in the frame of
    /// the base's tangent plane at the cell's middle (a rotation only:
    /// `H` is a difference of points), cut to a line across the direction
    /// the curvatures don't depend on, as [`Offset::local_box`] does.
    fn pole_box(&self, p: &pole::Pole, cell: Cell) -> Option<[IVec3; 10]> {
        let (u, v) = (
            (cell[0][0] + cell[0][1]) / 2.0,
            (cell[1][0] + cell[1][1]) / 2.0,
        );
        let cell = match self.invariant() {
            Some(0) => [[u, u], cell[1]],
            Some(_) => [cell[0], [v, v]],
            None => cell,
        };
        let [s, r] = p.local([[u, u], [v, v]]).map(|x| x[0]);
        let e = p.h.eval(s, r);
        let n = self.base.normal(u, v)?;
        let f = Frame::new(Point3::ORIGIN, n.get(), e.du).ok()?;
        let turn = Rigid::from_frame(&f).inverse();
        Moved::of(&p.h, turn).jet3_box(p.local(cell))
    }

    /// The point's jets over a cell of a pole, by the base's parameters,
    /// from `H`'s enclosures in world axes.
    fn pole_jets_over(&self, p: &pole::Pole, cell: Cell) -> Option<JVec<Interval>> {
        let h = Sheet::of(&p.h).jet3_box(p.local(cell))?;
        let q = pole::pole_jets(h, p.t_over(cell), p, p.along(self.distance))?;
        Some(p.back(q))
    }

    /// The centred form's verdict over a cell: `M` at the cell's middle,
    /// in interval arithmetic on the point's derivatives, plus `∇M` over
    /// the cell times the cell's reach about its middle (the mean value
    /// theorem), in the frame of [`Offset::local_box`]. `None` where it
    /// can't tell.
    fn centred(&self, cell: Cell) -> Option<Over> {
        let (u, v) = (
            (cell[0][0] + cell[0][1]) / 2.0,
            (cell[1][0] + cell[1][1]) / 2.0,
        );
        let cell = match self.invariant() {
            Some(0) => [[u, u], cell[1]],
            Some(_) => [cell[0], [v, v]],
            None => cell,
        };
        let e = self.base.eval(u, v);
        let n = self.base.normal(u, v)?;
        let f = Frame::new(e.point, n.get(), e.du).ok()?;
        let r = Rigid::from_frame(&f).inverse();
        let moved = Moved::of(&self.base, r);
        let o = pole::centred(
            &moved.jet3_box(cell)?,
            &moved.jets3_at(u, v)?,
            cell,
            [u, v],
            self.distance,
        );
        matches!(o, Over::Is(_)).then_some(o)
    }

    /// The centred pole form's verdict on a cell of a pole's span that
    /// doesn't touch the row, `H` in the tangent frame at its middle,
    /// with the pole: the cell's jets are then the pole's.
    fn centred_pole(&self, cell: Cell) -> Option<(Over, &pole::Pole)> {
        // Only cells that touch no row come here (`certify` reads those
        // by the pole they touch).
        let p = self.pole_over(cell)?;
        if p.touches(cell) {
            return None;
        }
        let (u, v) = (
            (cell[0][0] + cell[0][1]) / 2.0,
            (cell[1][0] + cell[1][1]) / 2.0,
        );
        let [s, r] = p.local([[u, u], [v, v]]).map(|x| x[0]);
        let e = p.h.eval(s, r);
        let n = self.base.normal(u, v)?;
        let f = Frame::new(Point3::ORIGIN, n.get(), e.du).ok()?;
        let moved = Moved::of(&p.h, Rigid::from_frame(&f).inverse());
        let local = p.local(cell);
        let o = pole::centred_pole(
            &moved.jet3_box(local)?,
            &moved.jets3_at(s, r)?,
            local,
            [s, r],
            p.t_at(u, v),
            p.t_over(cell),
            p.sign,
            p.along(self.distance),
        );
        matches!(o, Over::Is(_)).then_some((o, p))
    }

    /// The direction along which the base's fundamental forms don't
    /// change: a revolution's angle, an extrusion's height.
    fn invariant(&self) -> Option<usize> {
        match self.base {
            Surface::Revolution(_) => Some(0),
            Surface::Extrusion(_) => Some(1),
            _ => None,
        }
    }

    /// The base's derivative enclosures over a cell, in the frame of its
    /// tangent plane at the cell's middle (`x` along `S_u`, `z` along the
    /// normal): there the derivatives' main components barely turn across
    /// the cell, so the fundamental forms come out far tighter than from
    /// world axes. `None` where the base has no normal at the middle.
    fn local_box(&self, cell: Cell) -> Option<[IVec3; 10]> {
        let (u, v) = (
            (cell[0][0] + cell[0][1]) / 2.0,
            (cell[1][0] + cell[1][1]) / 2.0,
        );
        // Turning a revolution about its axis, or moving an extrusion
        // along its direction, moves the base onto itself: its curvatures
        // are the same all along that way, so one line across is enough.
        let cell = match self.invariant() {
            Some(0) => [[u, u], cell[1]],
            Some(_) => [cell[0], [v, v]],
            None => cell,
        };
        let e = self.base.eval(u, v);
        let n = self.base.normal(u, v)?;
        let f = Frame::new(e.point, n.get(), e.du).ok()?;
        let r = Rigid::from_frame(&f).inverse();
        Moved::of(&self.base, r).jet3_box(cell)
    }

    /// The hull of the point's enclosures over every cell.
    fn cells_box(&self) -> Option<Box3> {
        let mut out: Option<Box3> = None;
        for &c in &self.cells {
            let b = point_box(&self.jet_box(c)?);
            out = Some(out.map_or(b, |o| o.union(&b)));
        }
        out
    }

    /// The pole a point is read through: of those whose span holds it,
    /// the one whose row is nearest. Where one span reaches from a row to
    /// the other (a profile of one piece between two poles), each pole's
    /// `H` has `H_s = 0` on the other's row, so the nearest is the one
    /// that's defined there (review of #1739).
    fn pole_at(&self, u: f64, v: f64) -> Option<&pole::Pole> {
        self.poles
            .iter()
            .filter(|p| p.holds_point(u, v))
            .min_by(|a, b| a.t_at(u, v).total_cmp(&b.t_at(u, v)))
    }

    /// The pole a cell is read through: of those whose span holds it, one
    /// it touches, else the one whose row is nearest, so that no pole is
    /// read at the other's row inside the cell. A cell that touches both
    /// rows can't be enclosed by either, and is halved.
    fn pole_over(&self, c: Cell) -> Option<&pole::Pole> {
        self.poles.iter().filter(|p| p.holds(c)).min_by(|a, b| {
            b.touches(c)
                .cmp(&a.touches(c))
                .then(a.t_over(c).lo().total_cmp(&b.t_over(c).lo()))
        })
    }

    /// The point's jets at `(u, v)`.
    pub(crate) fn jets_at(&self, u: f64, v: f64) -> JVec<f64> {
        if let Some(p) = self.pole_at(u, v) {
            let (u, v) = p.clamped(u, v);
            let [s, r] = p.local([[u, u], [v, v]]).map(|x| x[0]);
            let h = Sheet::of(&p.h)
                .jets3_at(s, r)
                .expect("a NURBS or a revolution");
            let q = pole::pole_jets(h, p.t_at(u, v), p, p.along(self.distance));
            return p.back(q.expect("a certified pole"));
        }
        let d = Sheet::of(&self.base)
            .jets3_at(u, v)
            .expect("an offset's base has third derivatives");
        offset_jets(d, self.distance).expect("a certified offset has a normal")
    }

    /// Enclosures of the point's jets over a box of parameters: the hull
    /// of those over its parts in the offset's cells ([`Offset::parts`]),
    /// each point's cut to its base's grown by `|d|`, where `O = S + d N`
    /// with `|N| = 1` lies however loosely the unit normal's interval came
    /// out (design 484, #599). Where the box meets no cell, over it at
    /// once. `None` where a part has no certified normal.
    pub(crate) fn jet_box(&self, rect: Cell) -> Option<JVec<Interval>> {
        self.jet_box_in(rect, &NONE)
    }

    /// [`Offset::jet_box`] through an operation's table: the same bits.
    pub(crate) fn jet_box_in(&self, rect: Cell, table: &Enclosures) -> Option<JVec<Interval>> {
        let parts = self.parts(rect, table)?;
        if parts.is_empty() {
            return self.jets_over(rect, table);
        }
        let mut out: Option<JVec<Interval>> = None;
        for (_, q) in parts {
            out = Some(match out {
                None => q,
                Some(o) => core::array::from_fn(|k| Jet {
                    v: o[k].v.hull(q[k].v),
                    d: core::array::from_fn(|i| o[k].d[i].hull(q[k].d[i])),
                    h: core::array::from_fn(|i| o[k].h[i].hull(q[k].h[i])),
                }),
            });
        }
        out
    }

    /// The point's jets over a box, from the base's third-order
    /// enclosures there, the point cut to the base's grown by `|d|`.
    fn jets_over(&self, c: Cell, table: &Enclosures) -> Option<JVec<Interval>> {
        if let Some(p) = self.pole_over(c) {
            let q = self.pole_jets_over(p, c)?;
            return Some(within_reach(
                q,
                Sheet::of(&self.base).jet3_box(c)?[0],
                self.distance,
            ));
        }
        let (d, n) = match &self.base {
            // Its normal depends on `u` alone (#1963, #2073): a trace asks
            // for the same `u` against hundreds of `v`.
            Surface::Extrusion(e) if c[0].iter().all(|u| u.is_finite()) => {
                let v = Interval::new(c[1][0], c[1][1])?;
                let jets = |curve, v| extruded3(e.dir().get(), curve, v);
                let (curve, n) = table.wall(e.id(), c[0], || {
                    let curve = e.curve().jet_box(c[0]);
                    (curve, unit_normal(&jets(curve, v)))
                });
                (jets(curve, v), n?)
            }
            base => {
                let d = Sheet::of(base).jet3_box(c)?;
                (d, unit_normal(&d)?)
            }
        };
        let q = moved_along(&d, n, self.distance);
        Some(within_reach(q, d[0], self.distance))
    }

    /// The point's jets over the parts of a box in the offset's cells,
    /// each part halved up to [`ENCLOSE_DEPTH`] times where the base's
    /// normal can't be certified over it whole. `None` where a part still
    /// has no certified normal.
    fn parts(&self, [ru, rv]: Cell, table: &Enclosures) -> Option<Vec<(Cell, JVec<Interval>)>> {
        let (pu, pv) = self.base.periods();
        let mut out = Vec::new();
        let mut stack: Vec<(Cell, u32)> = Vec::new();
        // A trace asks for many small boxes, each against every cell:
        // [`meets`] skips a cell [`cut`] would give nothing for, before it
        // allocates (plan 17.A's bars: `global_offset_props`' seed 3).
        for c in &self.cells {
            if !meets(c[0], ru, pu) || !meets(c[1], rv, pv) {
                continue;
            }
            for u in cut(c[0], ru, pu) {
                for v in cut(c[1], rv, pv) {
                    stack.push(([u, v], 0));
                }
            }
        }
        while let Some((c, depth)) = stack.pop() {
            let Some(q) = self.jets_over(c, table) else {
                if depth == ENCLOSE_DEPTH {
                    return None;
                }
                let k = usize::from(c[1][1] - c[1][0] > c[0][1] - c[0][0]);
                let m = (c[k][0] + c[k][1]) / 2.0;
                let (mut a, mut b) = (c, c);
                a[k][1] = m;
                b[k][0] = m;
                stack.push((a, depth + 1));
                stack.push((b, depth + 1));
                continue;
            };
            out.push((c, q));
        }
        Some(out)
    }

    pub(crate) fn point(&self, u: f64, v: f64) -> Point3 {
        let p = self.jets_at(u, v);
        Point3::new(p[0].v, p[1].v, p[2].v)
    }

    pub(crate) fn eval(&self, u: f64, v: f64) -> SurfaceEval {
        let p = self.jets_at(u, v);
        let part = |f: &dyn Fn(&Jet<f64>) -> f64| Vector3::new(f(&p[0]), f(&p[1]), f(&p[2]));
        SurfaceEval {
            point: Point3::ORIGIN + part(&|j| j.v),
            du: part(&|j| j.d[0]),
            dv: part(&|j| j.d[1]),
            duu: part(&|j| j.h[0]),
            duv: part(&|j| j.h[1]),
            dvv: part(&|j| j.h[2]),
        }
    }

    /// The base's normal, which is the offset's (see [`Offset::new`]),
    /// turned over where the offset is [`Offset::turned`].
    pub(crate) fn normal(&self, u: f64, v: f64) -> Option<UnitVector3> {
        let n = match self.pole_at(u, v) {
            Some(p) => p.normal(u, v)?,
            None => self.base.normal(u, v)?,
        };
        Some(if self.turned() { -n } else { n })
    }

    /// The base's periods in the directions the box covers whole.
    pub(crate) fn periods(&self) -> (Option<f64>, Option<f64>) {
        let whole = self.base.domain();
        let (pu, pv) = self.base.periods();
        let keep = |p: Option<f64>, k: usize| p.filter(|_| self.domain[k] == whole[k]);
        (keep(pu, 0), keep(pv, 1))
    }

    /// The base's genus when the box covers its whole domain.
    pub(crate) fn closed_genus(&self) -> Option<u32> {
        (self.domain == self.base.domain())
            .then(|| self.base.closed_genus())
            .flatten()
    }

    pub(crate) fn bounds(&self) -> Box3 {
        self.bounds
    }

    /// The nearest point, as [`nearest`] finds it from the offset's cells.
    pub(crate) fn project(&self, p: Point3) -> Projection<(f64, f64), Point3> {
        nearest(
            &Sheet::Offset(self),
            self.domain,
            self.periods(),
            &self.cells,
            p,
        )
    }

    /// The offset moved by a rigid transform; parameters are unchanged,
    /// and nothing is certified again.
    pub(crate) fn transformed(&self, r: &Rigid) -> Self {
        Self {
            base: self.base.transformed(r),
            distance: self.distance,
            domain: self.domain,
            turn: self.turn,
            cells: self.cells.clone(),
            poles: poles_within(&self.base.transformed(r), self.domain),
            bounds: moved_box(&self.bounds, |p| r.apply_point(p)),
            folds: self.folds.clone(),
            id: next_id(),
        }
    }

    /// The offset reflected by `m`: its base reflected, the box mapped as
    /// the base's parameters are, and the distance negated where the
    /// base's natural normal turns against the mirrored geometry.
    pub(crate) fn mirrored(&self, m: &Mirror) -> Result<(Self, ParamFlip), Error> {
        let (base, flip) = self.base.mirrored(m)?;
        let map = |c: Cell| -> Cell {
            match flip {
                ParamFlip::Kept => c,
                ParamFlip::U(at) => [[at - c[0][1], at - c[0][0]], c[1]],
                ParamFlip::V(at) => [c[0], [at - c[1][1], at - c[1][0]]],
            }
        };
        let distance = if flip.flips_normal() {
            -self.distance
        } else {
            self.distance
        };
        let mut cells: Vec<Cell> = self.cells.iter().map(|&c| map(c)).collect();
        cells.reverse();
        let domain = map(self.domain);
        let poles = poles_within(&base, domain);
        Ok((
            Self {
                base,
                distance,
                domain,
                turn: self.turn,
                cells,
                poles,
                bounds: moved_box(&self.bounds, |p| m.apply_point(p)),
                folds: self
                    .folds
                    .iter()
                    .map(|g| g.flipped(flip))
                    .collect::<Option<Vec<_>>>()
                    .ok_or(Error::Degenerate)?
                    .into(),
                id: next_id(),
            },
            flip,
        ))
    }

    /// Bounds over a parameter box, the worst of those from the
    /// enclosures over its parts in the offset's cells (see
    /// [`super::bound2::from_jets`]), a part halved where they let the
    /// normal turn across it by more than [`BOUND_TURN`].
    pub(crate) fn derivative_bound(&self, rect: Cell) -> SurfaceBound {
        let Some(parts) = self.parts(rect, &NONE) else {
            return super::bound2::INFINITE_BOUND;
        };
        if parts.is_empty() {
            return match self.jet_box(rect) {
                Some(q) => super::bound2::from_jets(&q),
                None => super::bound2::INFINITE_BOUND,
            };
        }
        let mut out = SurfaceBound {
            duu: 0.0,
            duv: 0.0,
            dvv: 0.0,
            turn_u: 0.0,
            turn_v: 0.0,
        };
        let mut stack: Vec<(Cell, JVec<Interval>, u32)> =
            parts.into_iter().map(|(c, q)| (c, q, 0)).collect();
        while let Some((c, q, depth)) = stack.pop() {
            let b = super::bound2::from_jets(&q);
            // The unit normal's interval over a long part bounds its turn
            // loosely: halve a part across which it may turn more than
            // [`BOUND_TURN`], up to [`BOUND_DEPTH`] times.
            let span = [c[0][1] - c[0][0], c[1][1] - c[1][0]];
            let turns = [b.turn_u * span[0], b.turn_v * span[1]];
            let loose = |t: f64| t.partial_cmp(&BOUND_TURN).is_none_or(|o| o.is_gt());
            if depth < BOUND_DEPTH && turns.iter().any(|&t| loose(t)) {
                // The direction it turns more along, or where neither
                // turn is bounded, the longer in model space.
                let reach = |k: usize| {
                    let speed: f64 = (0..3).map(|c| q[c].d[k].mag() * q[c].d[k].mag()).sum();
                    span[k] * crate::math::sqrt(speed)
                };
                let k = if turns[0].is_finite() || turns[1].is_finite() {
                    usize::from(turns[1].partial_cmp(&turns[0]).is_none_or(|o| o.is_gt()))
                } else {
                    usize::from(reach(1) > reach(0))
                };
                let m = (c[k][0] + c[k][1]) / 2.0;
                let (mut lo, mut hi) = (c, c);
                lo[k][1] = m;
                hi[k][0] = m;
                if let (Some(a), Some(z)) = (self.jets_over(lo, &NONE), self.jets_over(hi, &NONE)) {
                    stack.push((lo, a, depth + 1));
                    stack.push((hi, z, depth + 1));
                    continue;
                }
            }
            out.duu = out.duu.max(b.duu);
            out.duv = out.duv.max(b.duv);
            out.dvv = out.dvv.max(b.dvv);
            out.turn_u = out.turn_u.max(b.turn_u);
            out.turn_v = out.turn_v.max(b.turn_v);
        }
        out
    }
}

/// The point's enclosure `q` cut to its base point's `p` grown by `|d|`
/// each way: `O = S + d N` with `|N| = 1` lies there, however loosely the
/// unit normal's interval came out (design 484, #599).
fn within_reach(mut q: JVec<Interval>, p: IVec3, d: f64) -> JVec<Interval> {
    let reach = Interval::new(-d.abs(), d.abs()).expect("ordered");
    for k in 0..3 {
        let r = p[k] + reach;
        let (lo, hi) = (q[k].v.lo().max(r.lo()), q[k].v.hi().min(r.hi()));
        if let Some(v) = Interval::new(lo, hi) {
            q[k].v = v;
        }
    }
    q
}

/// `b` cut to `by`, or `b` where they don't meet.
pub(crate) fn clip(b: &Box3, by: &Box3) -> Box3 {
    let (lo, hi) = (b.min().max(by.min()), b.max().min(by.max()));
    if lo.x <= hi.x && lo.y <= hi.y && lo.z <= hi.z {
        Box3::new(lo, hi)
    } else {
        *b
    }
}

/// The box of a point's enclosure.
pub(super) fn point_box(q: &JVec<Interval>) -> Box3 {
    Box3::new(
        Point3::new(q[0].v.lo(), q[1].v.lo(), q[2].v.lo()),
        Point3::new(q[0].v.hi(), q[1].v.hi(), q[2].v.hi()),
    )
}

/// A box holding the image of `b` under a rigid motion or a reflection.
pub(super) fn moved_box(b: &Box3, f: impl Fn(Point3) -> Point3) -> Box3 {
    let (lo, hi) = (b.min(), b.max());
    let corners = (0..8).map(|i| {
        f(Point3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        ))
    });
    let mut out: Option<Box3> = None;
    for c in corners {
        let p = Box3::new(c, c);
        out = Some(out.map_or(p, |o| o.union(&p)));
    }
    let o = out.expect("eight corners");
    o.grow(1e-12 * (1.0 + o.max().to_vector().length()))
}

pub(crate) mod fit;
pub(crate) mod fold;
pub(crate) mod pole;

#[cfg(test)]
pub(crate) mod tests;
