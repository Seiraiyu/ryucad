//! Measures (design 1144, 12.C): what a testbench judges, computed from
//! a run's waveforms. The engine answers its own accepted points, never a
//! printing grid, so values between points are interpolated here by one
//! fixed formula: linearly in the sweep (a time, a swept source's value),
//! and in the logarithm of frequency for an AC sweep, where magnitudes
//! are in decibels and phases in degrees. Averages and RMS values are
//! integrals by the trapezoidal rule over the points in index order.
//!
//! A value is rounded once, to its quantity's grid ([`GRIDS`]), and its
//! limits judge the rounded value, so a value and its verdict are the
//! same on every machine that computes the same waveforms. A measure that
//! can't be computed (no crossing in its window, a window outside the
//! run, a flat signal) has no value: [`Unmeasured`], with a reason word.

use super::bench::{AnalysisKind, Bench, Edge, Measure, Quantity, Threshold, What, unit};
use ryu_doc::units::Dim;
use ryu_spice::core::C64;

/// A probe's vector in one analysis: reals, or for an AC sweep complex
/// values.
#[derive(Clone, Debug, PartialEq)]
pub enum Data {
    Real(Vec<f64>),
    Complex(Vec<C64>),
}

/// Why a measure has no value: a reason word (`no_crossing`,
/// `outside_run`, `flat`, `no_step`, `too_few_points`, `zero_magnitude`,
/// `not_finite`, `bad_value`, `wrong_data`) and a sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unmeasured {
    pub reason: &'static str,
    pub message: String,
}

fn unmeasured(reason: &'static str, message: impl Into<String>) -> Unmeasured {
    Unmeasured {
        reason,
        message: message.into(),
    }
}

/// Each quantity's grid, as a power of ten of its SI unit: the
/// picosecond, the microvolt, the picoampere, the millihertz, and the
/// hundredth of a decibel, a degree and a percent.
pub const GRIDS: [(Quantity, i32); 7] = [
    (Quantity::Time, -12),
    (Quantity::Voltage, -6),
    (Quantity::Current, -12),
    (Quantity::Frequency, -3),
    (Quantity::Decibel, -2),
    (Quantity::Degree, -2),
    (Quantity::Percent, -2),
];

/// A quantity's grid, as a power of ten.
pub fn grid(q: Quantity) -> i32 {
    GRIDS.iter().find(|(x, _)| *x == q).map_or(0, |(_, e)| *e)
}

/// Ten to the `k`, the nearest `f64` to the decimal (exact up to 1e22).
pub fn pow10(k: i32) -> f64 {
    format!("1e{k}").parse().unwrap_or(f64::NAN)
}

/// `si`, a value in its quantity's SI unit (decibels, degrees and
/// percents as they are), rounded once to the quantity's grid and given
/// in `unit_name`: the nearest `f64` to that decimal, so `1.5e-9` s in
/// `ns` is `1.5`. `None` for a unit [`super::bench::UNITS`] lacks, or a
/// value too large to round.
pub fn rounded(si: f64, unit_name: &str) -> Option<f64> {
    let (q, e) = unit(unit_name)?;
    let g = grid(q);
    let n = (si * pow10(-g)).round();
    if !n.is_finite() {
        return None;
    }
    let v = n / pow10(e - g);
    Some(if v == 0.0 { 0.0 } else { v })
}

/// A run's points in a window: the sweep values and the probe's values.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub x: Vec<f64>,
    pub y: Vec<f64>,
}

/// `y` at `at`, linearly between the two points around it (the first
/// such pair; a pair at one sweep value gives its later value).
pub fn interp(x: &[f64], y: &[f64], at: f64) -> Option<f64> {
    let n = x.len().min(y.len());
    if n == 0 || at < x[0] || at > x[n - 1] {
        return None;
    }
    if n == 1 || at == x[0] {
        return Some(y[0]);
    }
    for i in 0..n - 1 {
        if x[i] <= at && at <= x[i + 1] {
            let w = x[i + 1] - x[i];
            if w <= 0.0 {
                return Some(y[i + 1]);
            }
            return Some(y[i] + (at - x[i]) * (y[i + 1] - y[i]) / w);
        }
    }
    None
}

/// The points of `x`, `y` within `from` to `to` (each the run's end when
/// absent), with the values at the window's ends interpolated in.
pub fn window(
    x: &[f64],
    y: &[f64],
    from: Option<f64>,
    to: Option<f64>,
) -> Result<Series, Unmeasured> {
    let n = x.len().min(y.len());
    if n < 2 {
        return Err(unmeasured(
            "too_few_points",
            format!("the run has {n} point(s); a sweep measure needs two"),
        ));
    }
    let (first, last) = (x[0], x[n - 1]);
    let from = from.unwrap_or(first);
    let to = to.unwrap_or(last);
    if from < first || to > last || from >= to {
        return Err(unmeasured(
            "outside_run",
            format!("the window {from:e} to {to:e} isn't within the run's {first:e} to {last:e}"),
        ));
    }
    let mut s = Series {
        x: vec![from],
        y: vec![interp(&x[..n], &y[..n], from).unwrap_or(y[0])],
    };
    for i in 0..n {
        if x[i] > from && x[i] < to {
            s.x.push(x[i]);
            s.y.push(y[i]);
        }
    }
    s.x.push(to);
    s.y.push(interp(&x[..n], &y[..n], to).unwrap_or(y[n - 1]));
    Ok(s)
}

/// Every crossing of `level` on `edge`, in order: going up, a pair of
/// points from below the level to at or above it; going down, from
/// above to at or below. A signal that starts at the level hasn't
/// crossed it. The sweep value is interpolated linearly.
pub fn crossings(s: &Series, level: f64, edge: Edge) -> Vec<f64> {
    let mut out = Vec::new();
    for i in 0..s.x.len().saturating_sub(1) {
        let (a, b) = (s.y[i], s.y[i + 1]);
        let rise = a < level && b >= level;
        let fall = a > level && b <= level;
        let counts = match edge {
            Edge::Rise => rise,
            Edge::Fall => fall,
            Edge::Either => rise || fall,
        };
        if counts {
            out.push(s.x[i] + (level - a) * (s.x[i + 1] - s.x[i]) / (b - a));
        }
    }
    out
}

/// The first crossing at or after `after`.
fn first_after(s: &Series, level: f64, edge: Edge, after: f64) -> Option<f64> {
    crossings(s, level, edge).into_iter().find(|t| *t >= after)
}

/// The least and greatest values.
fn range(s: &Series) -> (f64, f64) {
    s.y.iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(*v), hi.max(*v))
        })
}

/// The integral of `f(y)` over the window by the trapezoidal rule, in
/// index order, and the window's width.
fn integral(s: &Series, f: impl Fn(f64) -> f64) -> (f64, f64) {
    let mut sum = 0.0;
    for i in 0..s.x.len().saturating_sub(1) {
        sum += (s.x[i + 1] - s.x[i]) * (f(s.y[i]) + f(s.y[i + 1])) / 2.0;
    }
    (sum, s.x[s.x.len() - 1] - s.x[0])
}

/// A value's text in `dim`'s SI unit.
fn si(text: &str, dim: Dim) -> Result<f64, Unmeasured> {
    super::value::read(text, dim)
        .and_then(|d| d.to_string().parse().ok())
        .ok_or_else(|| unmeasured("bad_value", format!("{text:?} isn't a {}", dim.name())))
}

fn opt_si(text: &Option<String>, dim: Option<Dim>) -> Result<Option<f64>, Unmeasured> {
    match (text, dim) {
        (Some(t), Some(d)) => si(t, d).map(Some),
        _ => Ok(None),
    }
}

/// Decibels of a magnitude.
pub fn db(mag: f64) -> f64 {
    20.0 * ryu_math::ln(mag) / ryu_math::ln(10.0)
}

/// An AC vector as a transfer: the probe, or the probe over `reference`.
fn transfer(of: &[C64], reference: Option<&[C64]>) -> Vec<C64> {
    match reference {
        None => of.to_vec(),
        Some(r) => of
            .iter()
            .zip(r)
            .map(|(a, b)| {
                let d = b.re * b.re + b.im * b.im;
                C64 {
                    re: (a.re * b.re + a.im * b.im) / d,
                    im: (a.im * b.re - a.re * b.im) / d,
                }
            })
            .collect(),
    }
}

/// An AC sweep's points over the natural logarithm of frequency, from
/// `f` of each value: the series every AC measure interpolates in.
fn log_series(freq: &[f64], h: &[C64], f: impl Fn(C64) -> f64) -> Result<Series, Unmeasured> {
    if freq.len() < 2 || freq[0] <= 0.0 {
        return Err(unmeasured(
            "too_few_points",
            "an AC measure needs two frequencies above zero",
        ));
    }
    let y: Vec<f64> = h.iter().map(|c| f(*c)).collect();
    if y.iter().any(|v| !v.is_finite()) {
        return Err(unmeasured(
            "zero_magnitude",
            "the probe's magnitude is zero (or its reference's is) somewhere in the sweep",
        ));
    }
    Ok(Series {
        x: freq.iter().map(|f| ryu_math::ln(*f)).collect(),
        y,
    })
}

/// Phases unwrapped along the sweep: each step taken the short way round.
pub fn unwrapped(h: &[C64]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::with_capacity(h.len());
    for c in h {
        let mut p = c.phase_deg();
        if let Some(prev) = out.last() {
            while p - prev > 180.0 {
                p -= 360.0;
            }
            while p - prev < -180.0 {
                p += 360.0;
            }
        }
        out.push(p);
    }
    out
}

/// A phase in `(-180, 180]`.
fn wrapped(p: f64) -> f64 {
    let mut p = p;
    while p > 180.0 {
        p -= 360.0;
    }
    while p <= -180.0 {
        p += 360.0;
    }
    p
}

fn no_crossing(what: &str) -> Unmeasured {
    unmeasured("no_crossing", format!("no {what} in the window"))
}

/// Measure `m` of testbench `b` in SI units (decibels, degrees and
/// percents as they are), before rounding: from the analysis's sweep
/// values `x` (empty for an operating point), its probe's data `of`, and
/// its reference probe's, when it names one.
pub fn compute(
    b: &Bench,
    m: &Measure,
    x: &[f64],
    of: &Data,
    reference: Option<&Data>,
) -> Result<f64, Unmeasured> {
    let a = b
        .analysis(&m.analysis)
        .ok_or_else(|| unmeasured("bad_value", format!("no analysis {}", m.analysis)))?;
    let probe_dim = b.probe(&m.of).map_or(Dim::VOLTAGE, |p| p.dim());
    let sweep = b.sweep_dim(a);
    let value = match (a.kind, of) {
        (AnalysisKind::Op, Data::Real(v)) => {
            let v = *v
                .first()
                .ok_or_else(|| unmeasured("too_few_points", "the operating point has no value"))?;
            match m.what {
                What::Rms => v.abs(),
                _ => v,
            }
        }
        (AnalysisKind::Ac, Data::Complex(h)) => {
            let r = match reference {
                Some(Data::Complex(r)) => Some(r.as_slice()),
                Some(Data::Real(_)) => {
                    return Err(unmeasured("wrong_data", "the reference isn't an AC vector"));
                }
                None => None,
            };
            ac(m, x, &transfer(h, r), probe_dim)?
        }
        (AnalysisKind::Dc | AnalysisKind::Tran, Data::Real(y)) => {
            let from = opt_si(&m.from, sweep)?;
            let to = opt_si(&m.to, sweep)?;
            let s = window(x, y, from, to)?;
            let r = match reference {
                Some(Data::Real(r)) => Some(window(x, r, from, to)?),
                Some(Data::Complex(_)) => {
                    return Err(unmeasured(
                        "wrong_data",
                        "the reference isn't a real vector",
                    ));
                }
                None => None,
            };
            real(m, x, y, &s, r.as_ref(), sweep, probe_dim)?
        }
        _ => {
            return Err(unmeasured(
                "wrong_data",
                "the probe's vector doesn't fit the analysis",
            ));
        }
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(unmeasured("not_finite", "the value isn't a finite number"))
    }
}

/// A measure of a real sweep (`dc`, `tran`) over window `s`.
fn real(
    m: &Measure,
    x: &[f64],
    y: &[f64],
    s: &Series,
    r: Option<&Series>,
    sweep: Option<Dim>,
    probe_dim: Dim,
) -> Result<f64, Unmeasured> {
    let edge = m.edge.unwrap_or_default();
    let last = s.y[s.y.len() - 1];
    let first = s.y[0];
    Ok(match m.what {
        What::ValueAt => {
            let at = opt_si(&m.at, sweep)?
                .ok_or_else(|| unmeasured("bad_value", "value_at needs at"))?;
            interp(x, y, at)
                .ok_or_else(|| unmeasured("outside_run", format!("{at:e} isn't within the run")))?
        }
        What::Min => range(s).0,
        What::Max => range(s).1,
        What::Average => {
            let (sum, w) = integral(s, |v| v);
            sum / w
        }
        What::Rms => {
            let (sum, w) = integral(s, |v| v * v);
            ryu_math::sqrt(sum / w)
        }
        What::RiseTime | What::FallTime => {
            let (l1, l2) = match (&m.low, &m.high) {
                (Some(Threshold::Level(a)), Some(Threshold::Level(b))) => {
                    (si(a, probe_dim)?, si(b, probe_dim)?)
                }
                (low, high) => {
                    let (lo, hi) = range(s);
                    if hi <= lo {
                        return Err(unmeasured("flat", "the signal is flat over the window"));
                    }
                    let f = |t: &Option<Threshold>, or: f64| match t {
                        Some(Threshold::Fraction(f)) => Ok(*f),
                        None => Ok(or),
                        Some(Threshold::Level(_)) => Err(unmeasured(
                            "bad_value",
                            "low and high are both fractions or both levels",
                        )),
                    };
                    (
                        lo + f(low, 0.1)? * (hi - lo),
                        lo + f(high, 0.9)? * (hi - lo),
                    )
                }
            };
            let (start, end, e) = if m.what == What::RiseTime {
                (l1, l2, Edge::Rise)
            } else {
                (l2, l1, Edge::Fall)
            };
            let t1 = first_after(s, start, e, f64::NEG_INFINITY)
                .ok_or_else(|| no_crossing("crossing of the first threshold"))?;
            let t2 = first_after(s, end, e, t1)
                .ok_or_else(|| no_crossing("crossing of the second threshold"))?;
            t2 - t1
        }
        What::Delay => {
            let r = r.ok_or_else(|| unmeasured("bad_value", "delay needs a reference"))?;
            let mid = |s: &Series| {
                let (lo, hi) = range(s);
                lo + (hi - lo) / 2.0
            };
            let level = opt_si(&m.level, Some(probe_dim))?;
            let t0 = first_after(r, level.unwrap_or_else(|| mid(r)), edge, f64::NEG_INFINITY)
                .ok_or_else(|| no_crossing("crossing of the reference"))?;
            let t1 = first_after(s, level.unwrap_or_else(|| mid(s)), edge, t0)
                .ok_or_else(|| no_crossing("crossing after the reference's"))?;
            t1 - t0
        }
        What::Overshoot => {
            let step = last - first;
            if step == 0.0 {
                return Err(unmeasured("no_step", "the window ends where it starts"));
            }
            let (lo, hi) = range(s);
            let peak = if step > 0.0 { hi } else { lo };
            (peak - last) / step * 100.0
        }
        What::Settling => {
            let step = last - first;
            if step == 0.0 {
                return Err(unmeasured("no_step", "the window ends where it starts"));
            }
            let band = m.band.unwrap_or(0.02) * step.abs();
            match (0..s.y.len()).rev().find(|i| (s.y[*i] - last).abs() > band) {
                None => 0.0,
                Some(i) => {
                    let level = if s.y[i] > last {
                        last + band
                    } else {
                        last - band
                    };
                    let (a, b) = (s.y[i], s.y[i + 1]);
                    let t = s.x[i] + (level - a) * (s.x[i + 1] - s.x[i]) / (b - a);
                    t - s.x[0]
                }
            }
        }
        What::Crossing => {
            let level = opt_si(&m.level, Some(probe_dim))?
                .ok_or_else(|| unmeasured("bad_value", "crossing needs a level"))?;
            first_after(s, level, edge, f64::NEG_INFINITY)
                .ok_or_else(|| no_crossing("crossing of the level"))?
        }
        What::GainAt | What::PhaseAt | What::Bandwidth3db => {
            return Err(unmeasured("wrong_data", "an AC measure needs an AC sweep"));
        }
    })
}

/// A measure of an AC sweep's transfer `h` (the probe, or the probe
/// over its reference), interpolated in the logarithm of frequency.
fn ac(m: &Measure, freq: &[f64], h: &[C64], probe_dim: Dim) -> Result<f64, Unmeasured> {
    let at = opt_si(&m.at, Some(Dim::FREQUENCY))?;
    let at_ln = |at: Option<f64>| -> Result<f64, Unmeasured> {
        let at = at.ok_or_else(|| unmeasured("bad_value", "the measure needs at"))?;
        if at <= 0.0 {
            return Err(unmeasured("outside_run", "a frequency above zero"));
        }
        Ok(ryu_math::ln(at))
    };
    let outside = || unmeasured("outside_run", "the frequency isn't within the sweep");
    Ok(match m.what {
        What::GainAt => {
            let s = log_series(freq, h, |c| db(c.abs()))?;
            interp(&s.x, &s.y, at_ln(at)?).ok_or_else(outside)?
        }
        What::PhaseAt => {
            let mut s = log_series(freq, h, |c| c.abs())?;
            s.y = unwrapped(h);
            wrapped(interp(&s.x, &s.y, at_ln(at)?).ok_or_else(outside)?)
        }
        What::Bandwidth3db => {
            let s = log_series(freq, h, |c| db(c.abs()))?;
            // The half-power point: 10·log10(2) dB, about 3.0103 dB.
            let level = s.y[0] - 10.0 * ryu_math::ln(2.0) / ryu_math::ln(10.0);
            let t = first_after(&s, level, Edge::Fall, f64::NEG_INFINITY)
                .ok_or_else(|| no_crossing("fall of 3 dB"))?;
            ryu_math::exp(t)
        }
        What::Crossing => {
            let level = opt_si(&m.level, Some(probe_dim))?
                .ok_or_else(|| unmeasured("bad_value", "crossing needs a level"))?;
            let s = log_series(freq, h, |c| c.abs())?;
            let t = first_after(&s, level, m.edge.unwrap_or_default(), f64::NEG_INFINITY)
                .ok_or_else(|| no_crossing("crossing of the level"))?;
            ryu_math::exp(t)
        }
        _ => return Err(unmeasured("wrong_data", "the measure reads a real sweep")),
    })
}

/// What a measure's limits say of its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Within its limits.
    Pass,
    /// Outside them: a `sim_measure` finding.
    Fail,
    /// A value with no limits to judge it.
    Report,
    /// No value: a `sim_measure` finding with the reason.
    Unmeasured,
    /// Its analysis didn't run (the run was refused first): the
    /// `sim_failed` finding speaks for it.
    NotRun,
}

/// A measure's result: its value rounded to its unit's grid, in its
/// unit, its limits and verdict; the reason when it has no value; the
/// ID of its finding, when it has one.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Outcome {
    pub id: crate::id::Id,
    pub what: What,
    pub of: crate::id::Id,
    pub analysis: crate::id::Id,
    pub unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    pub verdict: Verdict,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finding: Option<String>,
}

/// Measure `m` judged: computed (`None` when its analysis didn't run),
/// rounded once, and its limits applied to the rounded value.
pub fn judge(m: &Measure, computed: Option<Result<f64, Unmeasured>>) -> Outcome {
    let mut o = Outcome {
        id: m.id.clone(),
        what: m.what,
        of: m.of.clone(),
        analysis: m.analysis.clone(),
        unit: m.unit.clone(),
        value: None,
        min: m.limits.min,
        max: m.limits.max,
        verdict: Verdict::NotRun,
        reason: None,
        message: None,
        finding: None,
    };
    let Some(computed) = computed else {
        return o;
    };
    match computed.and_then(|v| {
        rounded(v, &m.unit)
            .ok_or_else(|| unmeasured("not_finite", "the value is too large to round"))
    }) {
        Err(u) => {
            o.verdict = Verdict::Unmeasured;
            o.reason = Some(u.reason);
            o.message = Some(u.message);
        }
        Ok(v) => {
            o.value = Some(v);
            let low = m.limits.min.is_some_and(|lo| v < lo);
            let high = m.limits.max.is_some_and(|hi| v > hi);
            o.verdict = if low || high {
                Verdict::Fail
            } else if m.limits.min.is_none() && m.limits.max.is_none() {
                Verdict::Report
            } else {
                Verdict::Pass
            };
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::bench::Limits;
    use serde_json::json;
    use std::f64::consts::PI;

    #[test]
    fn values_are_rounded_once_to_their_units_grid() {
        assert_eq!(rounded(1.234_567_89e-9, "ns"), Some(1.235));
        assert_eq!(rounded(1.234_567_89e-9, "ps"), Some(1235.0));
        assert_eq!(rounded(1.234_567_89e-9, "s"), Some(1.235e-9));
        assert_eq!(rounded(3.299_999_6, "V"), Some(3.3));
        assert_eq!(rounded(3.299_999_6, "mV"), Some(3300.0));
        assert_eq!(rounded(1.234_567e-6, "uA"), Some(1.234_567));
        assert_eq!(rounded(-3.010_299_9, "dB"), Some(-3.01));
        assert_eq!(rounded(-44.996, "deg"), Some(-45.0));
        assert_eq!(rounded(15_915.494_309, "kHz"), Some(15.915_494));
        assert_eq!(rounded(16.303, "%"), Some(16.3));
        assert_eq!(rounded(-1e-15, "V"), Some(0.0));
        assert_eq!(rounded(1.0, "ohm"), None);
        assert_eq!(rounded(f64::INFINITY, "V"), None);
    }

    #[test]
    fn every_unit_has_a_grid() {
        for (name, q, _) in crate::sim::bench::UNITS {
            assert!(GRIDS.iter().any(|(x, _)| *x == q), "{name}");
        }
    }

    #[test]
    fn values_between_points_are_linear_and_windows_take_their_ends() {
        let (x, y) = ([0.0, 1.0, 2.0, 2.0, 3.0], [0.0, 10.0, 20.0, 5.0, 5.0]);
        assert_eq!(interp(&x, &y, 0.25), Some(2.5));
        assert_eq!(interp(&x, &y, 2.0), Some(20.0));
        assert_eq!(interp(&x, &y, 2.5), Some(5.0));
        assert_eq!(interp(&x, &y, 3.5), None);
        let s = window(&x, &y, Some(0.5), Some(1.5)).unwrap();
        assert_eq!((s.x, s.y), (vec![0.5, 1.0, 1.5], vec![5.0, 10.0, 15.0]));
        let e = window(&x, &y, Some(-1.0), None).unwrap_err();
        assert_eq!(e.reason, "outside_run");
        assert_eq!(
            window(&[0.0], &[1.0], None, None).unwrap_err().reason,
            "too_few_points"
        );
    }

    #[test]
    fn crossings_go_one_way_and_a_start_at_the_level_isnt_one() {
        let s = Series {
            x: vec![0.0, 1.0, 2.0, 3.0],
            y: vec![0.5, 1.0, 0.0, 1.0],
        };
        assert_eq!(crossings(&s, 0.5, Edge::Rise), vec![2.5]);
        assert_eq!(crossings(&s, 0.5, Edge::Fall), vec![1.5]);
        assert_eq!(crossings(&s, 0.5, Edge::Either), vec![1.5, 2.5]);
    }

    /// A testbench with one analysis `a` of `kind` and probes `out` and
    /// `in` (voltages), for measures to read.
    fn bench(kind: &str) -> Bench {
        let mut a = json!({"id": "a", "kind": kind});
        if kind == "tran" {
            a["stop"] = json!("1");
        }
        serde_json::from_value(json!({
            "name": "t", "design": "d", "ground": "rail:gnd",
            "analyses": [a],
            "probes": [{"id": "out", "net": "out"}, {"id": "in", "net": "in"}]
        }))
        .unwrap()
    }

    fn measure(what: &str, unit: &str, extra: serde_json::Value) -> Measure {
        let mut m = json!({"id": "m", "of": "out", "what": what, "analysis": "a", "unit": unit});
        for (k, v) in extra.as_object().unwrap() {
            m[k] = v.clone();
        }
        serde_json::from_value(m).unwrap()
    }

    /// `n + 1` points of `f` from 0 to `stop`.
    fn sampled(stop: f64, n: usize, f: impl Fn(f64) -> f64) -> (Vec<f64>, Data) {
        let x: Vec<f64> = (0..=n).map(|i| stop * i as f64 / n as f64).collect();
        let y = x.iter().map(|t| f(*t)).collect();
        (x, Data::Real(y))
    }

    fn tran(what: &str, unit: &str, extra: serde_json::Value, x: &[f64], y: &Data) -> f64 {
        compute(&bench("tran"), &measure(what, unit, extra), x, y, None).unwrap()
    }

    const TAU: f64 = 1e-6;

    fn rc(t: f64) -> f64 {
        1.0 - ryu_math::exp(-t / TAU)
    }

    #[test]
    fn an_rcs_rise_time_is_rc_ln_9() {
        let (x, y) = sampled(20.0 * TAU, 20_000, rc);
        let got = tran("rise_time", "ns", json!({}), &x, &y);
        let want = TAU * ryu_math::ln(9.0);
        assert!((got - want).abs() < 1e-11, "{got} against {want}");
        // I²C's 30 % to 70 %: RC·ln(7/3).
        let got = tran("rise_time", "ns", json!({"low": 0.3, "high": 0.7}), &x, &y);
        let want = TAU * ryu_math::ln(7.0 / 3.0);
        assert!((got - want).abs() < 1e-11, "{got} against {want}");
    }

    /// Round sim-1: levels with units are absolute thresholds, as I²C's
    /// are of VDD: an RC settling at 0.9 V crosses 0.3 V and 0.7 V
    /// `τ·ln((0.9 − 0.3)/(0.9 − 0.7))` = `τ·ln 3` apart, where fractions
    /// of its own swing would give `τ·ln(7/3)`.
    #[test]
    fn levels_are_absolute_thresholds() {
        let (x, y) = sampled(20.0 * TAU, 20_000, |t| 0.9 * rc(t));
        let got = tran(
            "rise_time",
            "ns",
            json!({"low": "0.3 V", "high": "0.7 V"}),
            &x,
            &y,
        );
        let want = TAU * ryu_math::ln(3.0);
        assert!((got - want).abs() < 1e-11, "{got} against {want}");
        let got = tran("rise_time", "ns", json!({"low": 0.3, "high": 0.7}), &x, &y);
        let want = TAU * ryu_math::ln(7.0 / 3.0);
        assert!((got - want).abs() < 1e-11, "{got} against {want}");
        // Falling from 0.9 V: from 0.7 V down to 0.3 V, `τ·ln(7/3)`.
        let (x, y) = sampled(20.0 * TAU, 20_000, |t| 0.9 * (1.0 - rc(t)));
        let got = tran(
            "fall_time",
            "ns",
            json!({"low": "0.3 V", "high": "0.7 V"}),
            &x,
            &y,
        );
        let want = TAU * ryu_math::ln(7.0 / 3.0);
        assert!((got - want).abs() < 1e-11, "{got} against {want}");
        // A level never reached is no crossing.
        let (x, y) = sampled(20.0 * TAU, 20_000, |t| 0.9 * rc(t));
        let e = compute(
            &bench("tran"),
            &measure("rise_time", "ns", json!({"low": "0.3 V", "high": "0.95 V"})),
            &x,
            &y,
            None,
        )
        .unwrap_err();
        assert_eq!(e.reason, "no_crossing");
    }

    #[test]
    fn an_rcs_fall_time_is_rc_ln_9() {
        let (x, y) = sampled(20.0 * TAU, 20_000, |t| 1.0 - rc(t));
        let got = tran("fall_time", "ns", json!({}), &x, &y);
        let want = TAU * ryu_math::ln(9.0);
        assert!((got - want).abs() < 1e-11, "{got} against {want}");
        let e = compute(
            &bench("tran"),
            &measure("rise_time", "ns", json!({})),
            &x,
            &y,
            None,
        )
        .unwrap_err();
        assert_eq!(e.reason, "no_crossing");
    }

    #[test]
    fn an_rcs_settling_to_2_percent_is_rc_ln_50() {
        let (x, y) = sampled(20.0 * TAU, 20_000, rc);
        let got = tran("settling", "ns", json!({"band": 0.02}), &x, &y);
        let want = TAU * ryu_math::ln(50.0);
        assert!((got - want).abs() < 2e-11, "{got} against {want}");
    }

    #[test]
    fn a_second_order_steps_overshoot_is_its_closed_form() {
        let (zeta, w) = (0.3, 2.0 * PI * 1e6);
        let wd = w * ryu_math::sqrt(1.0 - zeta * zeta);
        let step = |t: f64| {
            1.0 - ryu_math::exp(-zeta * w * t)
                * (ryu_math::cos(wd * t)
                    + zeta / ryu_math::sqrt(1.0 - zeta * zeta) * ryu_math::sin(wd * t))
        };
        let (x, y) = sampled(20e-6, 200_000, step);
        let got = tran("overshoot", "%", json!({}), &x, &y);
        let want = 100.0 * ryu_math::exp(-zeta * PI / ryu_math::sqrt(1.0 - zeta * zeta));
        assert!((got - want).abs() < 1e-3, "{got} against {want}");
    }

    #[test]
    fn a_sines_average_rms_min_and_max_are_its_closed_forms() {
        let (x, y) = sampled(2e-3, 20_000, |t| 2.0 * ryu_math::sin(2.0 * PI * 1e3 * t));
        let avg = tran("average", "V", json!({}), &x, &y);
        assert!(avg.abs() < 1e-9, "{avg}");
        let rms = tran("rms", "V", json!({}), &x, &y);
        assert!((rms - ryu_math::sqrt(2.0)).abs() < 1e-6, "{rms}");
        let max = tran("max", "V", json!({}), &x, &y);
        assert!((max - 2.0).abs() < 1e-6, "{max}");
        // The first half period alone: the mean of a sine's arch is 2A/π.
        let half = tran("average", "V", json!({"to": "0.5 ms"}), &x, &y);
        assert!((half - 4.0 / PI).abs() < 1e-6, "{half}");
        let min = tran("min", "V", json!({"to": "0.5 ms"}), &x, &y);
        assert!(min.abs() < 1e-12, "{min}");
    }

    #[test]
    fn a_ramps_value_at_and_crossing_are_exact() {
        let (x, y) = sampled(1.0, 10, |t| 3.0 * t);
        assert_eq!(tran("value_at", "V", json!({"at": "0.25"}), &x, &y), 0.75);
        let c = tran(
            "crossing",
            "s",
            json!({"level": "1.5 V", "edge": "rise"}),
            &x,
            &y,
        );
        assert!((c - 0.5).abs() < 1e-15, "{c}");
        let e = compute(
            &bench("tran"),
            &measure("crossing", "s", json!({"level": "1.5 V", "edge": "fall"})),
            &x,
            &y,
            None,
        )
        .unwrap_err();
        assert_eq!(e.reason, "no_crossing");
        let e = compute(
            &bench("tran"),
            &measure("value_at", "V", json!({"at": "2"})),
            &x,
            &y,
            None,
        )
        .unwrap_err();
        assert_eq!(e.reason, "outside_run");
    }

    #[test]
    fn a_delay_is_between_two_probes_crossings() {
        let (x, input) = sampled(20.0 * TAU, 20_000, rc);
        let (_, out) = sampled(20.0 * TAU, 20_000, |t| rc((t - 2.0 * TAU).max(0.0)));
        let m = measure("delay", "ns", json!({"reference": "in"}));
        let got = compute(&bench("tran"), &m, &x, &out, Some(&input)).unwrap();
        assert!((got - 2.0 * TAU).abs() < 1e-11, "{got}");
    }

    /// A first-order low-pass at `fc`, ten points a decade from 1 Hz to
    /// 1 GHz.
    fn low_pass(fc: f64) -> (Vec<f64>, Data) {
        let f: Vec<f64> = (0..=90)
            .map(|i| ryu_math::pow(10.0, f64::from(i) / 10.0))
            .collect();
        let h = f
            .iter()
            .map(|f| {
                let r = f / fc;
                let d = 1.0 + r * r;
                C64 {
                    re: 1.0 / d,
                    im: -r / d,
                }
            })
            .collect();
        (f, Data::Complex(h))
    }

    fn ac_measure(what: &str, unit: &str, extra: serde_json::Value) -> Result<f64, Unmeasured> {
        let (f, h) = low_pass(1.0 / (2.0 * PI * 1e3 * 1e-7));
        compute(&bench("ac"), &measure(what, unit, extra), &f, &h, None)
    }

    #[test]
    fn a_low_pass_is_3_db_down_and_45_degrees_at_its_corner() {
        let fc = 1.0 / (2.0 * PI * 1e3 * 1e-7);
        let bw = ac_measure("bandwidth_3db", "Hz", json!({})).unwrap();
        assert!((bw / fc - 1.0).abs() < 2e-3, "{bw} against {fc}");
        let at = json!({"at": format!("{fc}")});
        let g = ac_measure("gain_at", "dB", at.clone()).unwrap();
        assert!((g + 3.0103).abs() < 0.02, "{g}");
        let p = ac_measure("phase_at", "deg", at).unwrap();
        assert!((p + 45.0).abs() < 0.2, "{p}");
        // A decade above: −20 dB a decade, near −20.04 dB.
        let g = ac_measure("gain_at", "dB", json!({"at": format!("{}", fc * 10.0)})).unwrap();
        assert!((g + 20.043).abs() < 0.02, "{g}");
        let e = ac_measure("gain_at", "dB", json!({"at": "10 GHz"})).unwrap_err();
        assert_eq!(e.reason, "outside_run");
    }

    #[test]
    fn a_gain_over_its_reference_divides_them() {
        let (f, h) = low_pass(1e3);
        let Data::Complex(v) = &h else { unreachable!() };
        let doubled: Vec<C64> = v
            .iter()
            .map(|c| C64 {
                re: 2.0 * c.re,
                im: 2.0 * c.im,
            })
            .collect();
        let m = measure("gain_at", "dB", json!({"at": "1", "reference": "in"}));
        let g = compute(&bench("ac"), &m, &f, &h, Some(&Data::Complex(doubled))).unwrap();
        assert!(
            (g + 20.0 * ryu_math::ln(2.0) / ryu_math::ln(10.0)).abs() < 1e-9,
            "{g}"
        );
    }

    #[test]
    fn an_operating_point_has_one_value() {
        let m = measure("value_at", "V", json!({}));
        let b = bench("op");
        assert_eq!(compute(&b, &m, &[], &Data::Real(vec![5.0]), None), Ok(5.0));
    }

    #[test]
    fn limits_judge_the_rounded_value() {
        let mut m = measure("rise_time", "ns", json!({}));
        m.limits = Limits {
            min: None,
            max: Some(1000.0),
        };
        // 1000.0004 ns rounds to 1000 ns: within.
        let o = judge(&m, Some(Ok(1.000_000_4e-6)));
        assert_eq!((o.value, o.verdict), (Some(1000.0), Verdict::Pass));
        let o = judge(&m, Some(Ok(1.000_001e-6)));
        assert_eq!((o.value, o.verdict), (Some(1000.001), Verdict::Fail));
        m.limits = Limits::default();
        assert_eq!(judge(&m, Some(Ok(1e-6))).verdict, Verdict::Report);
        let o = judge(&m, Some(Err(no_crossing("crossing"))));
        assert_eq!(
            (o.verdict, o.reason, o.value),
            (Verdict::Unmeasured, Some("no_crossing"), None)
        );
        assert_eq!(judge(&m, None).verdict, Verdict::NotRun);
    }
}
