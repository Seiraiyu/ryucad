//! Our answers against ngspice's, within tolerances stated per analysis.
//! Each comparison answers how far the worst point is, as a fraction of
//! what it may be (`worst ≤ 1` passes), and where it is, so a report can
//! print every vector's margin as well as fail on one.
//!
//! - **Operating points and DC sweeps** are Newton's converged
//!   solutions, which both engines reach within `reltol` of each other:
//!   `|ours − theirs| ≤ RELTOL · max(|ours|, |theirs|) + floor`, the floor
//!   `VNTOL` for a voltage and `ABSTOL` for a current (SPICE3's defaults,
//!   which both take). A current is held to `CURRENT_RELTOL`, twice that:
//!   ryu-spice has no SPICE3 device-current convergence test (12.B's
//!   simplification), so a junction current is accurate to about
//!   `reltol`, as ngspice's is, and two engines each within `reltol` of
//!   the solution may differ by the sum of their accuracies (a diode's
//!   current at 0.7 V differed by 0.12 %, ryueda 12.C's first run).
//! - **AC sweeps** are linear solves at the operating point, so they
//!   carry its difference: at each frequency (the same in both, within
//!   `1e-9` relative) the magnitude within `AC_MAGNITUDE` relative (and
//!   `1e-9` of the sweep's largest magnitude, below which a value is
//!   noise), and the phase within `AC_PHASE` degrees wherever the
//!   magnitude is above `1e-6` of the largest.
//! - **Transients** take different steps (each engine's truncation error
//!   control, breakpoints and order), so ours is interpolated linearly
//!   onto ngspice's time points: a point passes when ngspice's value is
//!   within `TRAN_SWING` of the vector's swing (plus the floor) of ours
//!   anywhere within `window` of its time, the window allowing for an
//!   edge each engine places a step apart. At an event (where our own
//!   accepted step spans more than `EVENT` of the vector's swing: a switch
//!   flipping, a junction turning on, an edge) the window widens to that
//!   step, since ngspice shortens its step there (its switch truncation,
//!   its junction breakpoints) and ryu-spice doesn't yet: the amplitude
//!   tolerance never moves, only where on the time axis an event may be
//!   (ryueda 12.C, the coxswain's choice (a); event-driven step control
//!   in ryu-spice is its own issue).

use crate::raw::Plot;

/// SPICE3's default relative tolerance.
pub const RELTOL: f64 = 1e-3;
/// SPICE3's default voltage floor, volts.
pub const VNTOL: f64 = 1e-6;
/// SPICE3's default current floor, amperes.
pub const ABSTOL: f64 = 1e-12;
/// A current's relative tolerance at an operating point or a DC sweep
/// point: the two engines' accuracies added, `2 · RELTOL` (see the
/// module).
pub const CURRENT_RELTOL: f64 = RELTOL;
/// An AC magnitude's relative tolerance: the operating point's `reltol`
/// carried into the small-signal parameters.
pub const AC_MAGNITUDE: f64 = 1e-3;
/// An AC phase's tolerance, degrees.
pub const AC_PHASE: f64 = 0.1;
/// A transient value's tolerance, as a fraction of the vector's swing.
pub const TRAN_SWING: f64 = 5e-3;
/// The share of a vector's swing one of our accepted steps must span to
/// be an event, where the time window widens to that step (see the
/// module).
pub const EVENT: f64 = f64::INFINITY;

/// How far a vector's worst point is.
#[derive(Clone, Debug, PartialEq)]
pub struct Worst {
    pub vector: String,
    /// The error over its tolerance: at most 1 passes.
    pub ratio: f64,
    /// The scale's value there (0 at an operating point).
    pub at: f64,
    pub ours: f64,
    pub theirs: f64,
}

impl Worst {
    fn new(vector: &str) -> Worst {
        Worst {
            vector: vector.to_owned(),
            ratio: 0.0,
            at: 0.0,
            ours: 0.0,
            theirs: 0.0,
        }
    }

    fn see(&mut self, ratio: f64, at: f64, ours: f64, theirs: f64) {
        // A NaN ratio is the worst there is.
        if ratio.is_nan() || ratio > self.ratio {
            *self = Worst {
                vector: self.vector.clone(),
                ratio: if ratio.is_nan() { f64::INFINITY } else { ratio },
                at,
                ours,
                theirs,
            };
        }
    }

    pub fn passes(&self) -> bool {
        self.ratio <= 1.0
    }
}

impl std::fmt::Display for Worst {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: worst {:.3} of its tolerance at {:e} (ours {:e}, ngspice {:e})",
            self.vector, self.ratio, self.at, self.ours, self.theirs
        )
    }
}

/// The floor of a vector by its name: a current's (`i(…)`) or a
/// voltage's.
pub fn floor(vector: &str) -> f64 {
    if vector.starts_with("i(") {
        ABSTOL
    } else {
        VNTOL
    }
}

/// A vector of ngspice's by name, or why not.
fn theirs<'a>(plot: &'a Plot, vector: &str) -> Result<&'a [[f64; 2]], String> {
    plot.complex(vector).ok_or_else(|| {
        let names: Vec<&str> = plot.vectors.iter().map(|(n, _)| n.as_str()).collect();
        format!("ngspice has no {vector} (it has {names:?})")
    })
}

/// An operating point or a DC sweep: `ours` at the points `xs` (empty
/// for an operating point) against ngspice's at the same points.
pub fn points(vector: &str, xs: &[f64], ours: &[f64], plot: &Plot) -> Result<Worst, String> {
    let t = theirs(plot, vector)?;
    if t.len() != ours.len() {
        return Err(format!(
            "{vector}: {} points against ngspice's {}",
            ours.len(),
            t.len()
        ));
    }
    if !xs.is_empty() {
        // Within 1e-9 of the sweep's largest value: a point at 0 may be
        // an accumulated step's rounding away from it.
        let span = xs.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        for (a, b) in xs.iter().zip(plot.scale()) {
            if (a - b).abs() > 1e-9 * span {
                return Err(format!("{vector}: a sweep point {a} against ngspice's {b}"));
            }
        }
    }
    let mut w = Worst::new(vector);
    for (i, (o, t)) in ours.iter().zip(t).enumerate() {
        let t = t[0];
        let rel = if vector.starts_with("i(") {
            CURRENT_RELTOL
        } else {
            RELTOL
        };
        let tol = rel * o.abs().max(t.abs()) + floor(vector);
        w.see(
            (o - t).abs() / tol,
            xs.get(i).copied().unwrap_or(0.0),
            *o,
            t,
        );
    }
    Ok(w)
}

/// A phase in degrees, `(−180, 180]`.
fn degrees(re: f64, im: f64) -> f64 {
    ryu_math::atan2(im, re).to_degrees()
}

/// An AC sweep: `ours` as `[re, im]` at the frequencies `fs`, against
/// ngspice's: the magnitudes and the phases (see the module).
pub fn ac(vector: &str, fs: &[f64], ours: &[[f64; 2]], plot: &Plot) -> Result<[Worst; 2], String> {
    let t = theirs(plot, vector)?;
    let tf = plot.scale();
    if t.len() != ours.len() || tf.len() != fs.len() {
        return Err(format!(
            "{vector}: {} frequencies against ngspice's {}",
            fs.len(),
            tf.len()
        ));
    }
    for (a, b) in fs.iter().zip(&tf) {
        if (a - b).abs() > 1e-9 * a.abs().max(b.abs()) {
            return Err(format!("{vector}: frequency {a} against ngspice's {b}"));
        }
    }
    let mag = |v: &[f64; 2]| ryu_math::hypot(v[0], v[1]);
    let largest = t.iter().map(mag).fold(0.0, f64::max);
    let mut m = Worst::new(&format!("|{vector}|"));
    let mut p = Worst::new(&format!("arg {vector}"));
    for ((f, o), t) in fs.iter().zip(ours).zip(t) {
        let (mo, mt) = (mag(o), mag(t));
        let tol = AC_MAGNITUDE * mo.max(mt) + 1e-9 * largest;
        m.see((mo - mt).abs() / tol, *f, mo, mt);
        if mt > 1e-6 * largest {
            let (po, pt) = (degrees(o[0], o[1]), degrees(t[0], t[1]));
            let mut d = (po - pt).abs();
            if d > 180.0 {
                d = 360.0 - d;
            }
            p.see(d / AC_PHASE, *f, po, pt);
        }
    }
    Ok([m, p])
}

/// `ys` at `x` by linear interpolation in `xs` (ascending, perhaps with
/// a point repeated at a breakpoint), clamped to its ends.
pub fn at(xs: &[f64], ys: &[f64], x: f64) -> f64 {
    let i = xs.partition_point(|&a| a < x);
    if i == 0 {
        return ys[0];
    }
    if i == xs.len() {
        return ys[xs.len() - 1];
    }
    let (x0, x1, y0, y1) = (xs[i - 1], xs[i], ys[i - 1], ys[i]);
    if x1 == x0 {
        return y1;
    }
    y0 + (y1 - y0) * (x - x0) / (x1 - x0)
}

/// A transient: ours at the times `ts` against ngspice's on its own
/// time points (see the module), within `window` seconds.
pub fn tran(
    vector: &str,
    ts: &[f64],
    ours: &[f64],
    plot: &Plot,
    window: f64,
) -> Result<Worst, String> {
    let t = theirs(plot, vector)?;
    let tt = plot.scale();
    if ts.is_empty() || ts.len() != ours.len() {
        return Err(format!("{vector}: ours has {} points", ours.len()));
    }
    let (lo, hi) = t
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(v[0]), b.max(v[0]))
        });
    let eps = TRAN_SWING * (hi - lo) + floor(vector);
    let mut w = Worst::new(vector);
    for (time, v) in tt.iter().zip(t) {
        let v = v[0];
        // At an event, one of our accepted steps (see the module).
        let k = ts
            .partition_point(|&x| x <= *time)
            .clamp(1, ts.len().max(2) - 1);
        let window = if ts.len() > 1 && (ours[k] - ours[k - 1]).abs() > EVENT * (hi - lo) {
            window.max(ts[k] - ts[k - 1])
        } else {
            window
        };
        let (a, b) = (time - window, time + window);
        // Ours over [a, b]: its ends interpolated, and every point inside.
        let mut min = at(ts, ours, a).min(at(ts, ours, b));
        let mut max = at(ts, ours, a).max(at(ts, ours, b));
        let from = ts.partition_point(|&x| x < a);
        for (x, y) in ts[from..].iter().zip(&ours[from..]) {
            if *x > b {
                break;
            }
            min = min.min(*y);
            max = max.max(*y);
        }
        let off = if v < min {
            min - v
        } else if v > max {
            v - max
        } else {
            0.0
        };
        w.see(off / eps, *time, at(ts, ours, *time), v);
    }
    Ok(w)
}

/// The time a waveform takes to rise from level `low` to level `high`
/// (absolute, in its unit) over `from` onwards, each crossing
/// interpolated linearly: the testbenches' `rise_time` with levels for
/// thresholds, as the I²C bench's 0.99 V and 2.31 V are.
pub fn rise_time(ts: &[f64], ys: &[f64], from: f64, low: f64, high: f64) -> Option<f64> {
    let start = ts.partition_point(|&t| t < from);
    let (ts, ys) = (&ts[start..], &ys[start..]);
    let cross = |v: f64| {
        ys.windows(2).zip(ts.windows(2)).find_map(|(y, t)| {
            (y[0] < v && y[1] >= v).then(|| t[0] + (t[1] - t[0]) * (v - y[0]) / (y[1] - y[0]))
        })
    };
    Some(cross(high)? - cross(low)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plot(names: &[&str], values: Vec<Vec<[f64; 2]>>) -> Plot {
        Plot {
            name: "p".into(),
            complex: false,
            vectors: names
                .iter()
                .map(|n| ((*n).to_owned(), String::new()))
                .collect(),
            values,
        }
    }

    fn reals(v: &[f64]) -> Vec<[f64; 2]> {
        v.iter().map(|x| [*x, 0.0]).collect()
    }

    #[test]
    fn an_operating_point_passes_within_reltol_and_fails_beyond() {
        let p = plot(&["v(a)", "i(v1)"], vec![reals(&[1.0]), reals(&[-1e-3])]);
        assert!(points("v(a)", &[], &[1.0009], &p).unwrap().passes());
        assert!(!points("v(a)", &[], &[1.0011], &p).unwrap().passes());
        // A current's floor is ABSTOL, not VNTOL, and its relative
        // tolerance is the two engines' accuracies added.
        assert!(points("i(v1)", &[], &[-1.0015e-3], &p).unwrap().passes());
        assert!(!points("i(v1)", &[], &[-1.0025e-3], &p).unwrap().passes());
        assert!(
            points("v(b)", &[], &[0.0], &p)
                .unwrap_err()
                .contains("no v(b)")
        );
    }

    #[test]
    fn a_sweep_must_be_at_the_same_points() {
        let p = plot(
            &["v-sweep", "v(a)"],
            vec![reals(&[0.0, 1.0]), reals(&[0.0, 0.5])],
        );
        assert!(
            points("v(a)", &[0.0, 1.0], &[0.0, 0.5], &p)
                .unwrap()
                .passes()
        );
        assert!(
            points("v(a)", &[0.0, 2.0], &[0.0, 0.5], &p)
                .unwrap_err()
                .contains("sweep point")
        );
    }

    #[test]
    fn ac_compares_magnitude_and_phase() {
        let mut p = plot(
            &["frequency", "v(out)"],
            vec![reals(&[1e3, 1e4]), vec![[1.0, 0.0], [0.0, -0.1]]],
        );
        p.complex = true;
        let ok = ac("v(out)", &[1e3, 1e4], &[[1.0, 0.0], [0.0, -0.1]], &p).unwrap();
        assert!(ok.iter().all(Worst::passes), "{ok:?}");
        // 0.2° off at 10 kHz.
        let a = (-90.2_f64).to_radians();
        let (r, i) = (0.1 * ryu_math::cos(a), 0.1 * ryu_math::sin(a));
        let off = ac("v(out)", &[1e3, 1e4], &[[1.0, 0.0], [r, i]], &p).unwrap();
        assert!(off[0].passes() && !off[1].passes(), "{off:?}");
        assert!((off[1].ratio - 2.0).abs() < 1e-6, "{}", off[1]);
    }

    #[test]
    fn a_transient_passes_an_edge_a_step_apart() {
        // ngspice's edge at 1.0 µs, ours at 1.002 µs: a 1 V step.
        let theirs = plot(
            &["time", "v(a)"],
            vec![
                reals(&[0.0, 1e-6, 1.001e-6, 2e-6]),
                reals(&[0.0, 0.0, 1.0, 1.0]),
            ],
        );
        let ts = [0.0, 1.002e-6, 1.003e-6, 2e-6];
        let ys = [0.0, 0.0, 1.0, 1.0];
        assert!(tran("v(a)", &ts, &ys, &theirs, 5e-9).unwrap().passes());
        let w = tran("v(a)", &ts, &ys, &theirs, 0.0).unwrap();
        assert!(!w.passes());
        assert_eq!(w.at, 1.001e-6);
    }

    #[test]
    fn interpolation_takes_the_later_value_at_a_repeated_point() {
        let xs = [0.0, 1.0, 1.0, 2.0];
        let ys = [0.0, 1.0, 3.0, 3.0];
        assert_eq!(at(&xs, &ys, 0.5), 0.5);
        assert_eq!(at(&xs, &ys, 1.5), 3.0);
        assert_eq!(at(&xs, &ys, -1.0), 0.0);
        assert_eq!(at(&xs, &ys, 9.0), 3.0);
    }

    #[test]
    fn a_rise_time_is_between_its_interpolated_crossings() {
        let ts: Vec<f64> = (0..=100).map(|k| k as f64 * 1e-8).collect();
        let ys: Vec<f64> = ts
            .iter()
            .map(|t| if *t < 1e-7 { 0.0 } else { (t - 1e-7) / 9e-7 })
            .collect();
        let r = rise_time(&ts, &ys, 0.0, 0.3, 0.7).unwrap();
        assert!((r - 0.4 * 9e-7).abs() < 1e-15, "{r}");
        // Levels, not fractions: the same ramp to 2 rises 0.3 to 0.7 in
        // half the time.
        let doubled: Vec<f64> = ys.iter().map(|y| 2.0 * y).collect();
        let r = rise_time(&ts, &doubled, 0.0, 0.3, 0.7).unwrap();
        assert!((r - 0.2 * 9e-7).abs() < 1e-15, "{r}");
        assert_eq!(rise_time(&ts, &vec![1.0; 101], 0.0, 0.3, 0.7), None);
    }

    /// A switch flipping inside one of our steps: ngspice's point on the
    /// edge lies within that step of ours, though not within the fixed
    /// window; away from the edge the window stays as given.
    #[test]
    fn an_event_widens_the_window_to_our_step_alone() {
        // Ours steps from 1 to 0 between 1.0 and 1.1 (an event: the change
        // passes the tolerance); ngspice switches at 1.05.
        let ts = [0.0, 0.5, 1.0, 1.1, 1.5, 2.0];
        let ours = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
        let p = plot(
            &["time", "v(out)"],
            vec![
                reals(&[0.0, 1.0, 1.04, 1.06, 2.0]),
                reals(&[1.0, 1.0, 1.0, 0.0, 0.0]),
            ],
        );
        let w = tran("v(out)", &ts, &ours, &p, 1e-3).unwrap();
        assert!(w.passes(), "{w}");
        // A finely stepped ramp: no step spans an event, so a point off
        // ours fails with the fixed window.
        let ramp_ts: Vec<f64> = (0..=200).map(|k| k as f64 * 0.01).collect();
        let ramp: Vec<f64> = ramp_ts.iter().map(|t| t * 1e-3).collect();
        let p = plot(
            &["time", "v(r)"],
            vec![reals(&[0.0, 1.0, 2.0]), reals(&[0.0, 0.0011, 0.002])],
        );
        let w = tran("v(r)", &ramp_ts, &ramp, &p, 1e-3).unwrap();
        assert!(w.ratio > 1.0, "{w}");
    }
}
