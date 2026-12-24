//! The time domain from S-parameters: networks resampled onto a uniform
//! grid from DC, and step responses through the band-limited inverse
//! transform with a raised-cosine window. A trace on `N` points `k·df`
//! is windowed by `W_k = (1 + cos(π·k/(N − 1)))/2`, extended to a real
//! response's Hermitian spectrum of `M = 4·(2N)` rounded up to a power of
//! two, inverted, and summed from the most negative time, so the step at
//! `t = 0` holds the window's pre-ringing. Times are `n/(M·df)`. The
//! window sets the rise time, which [`rise_time`] states.

use crate::complex::C64;
use crate::error::Error;
use crate::fft::ifft;
use crate::network::Network;

/// The impedance a reflection of 1 (an open) reads as in a TDR profile.
pub const OPEN_OHMS: f64 = 1e9;

/// `points` frequencies from DC to `to_hz`, evenly spaced.
pub fn uniform(to_hz: f64, points: usize) -> Result<Vec<f64>, Error> {
    if points < 2 || !to_hz.is_finite() || to_hz <= 0.0 {
        return Err(Error::invalid(format!(
            "a band of {points} points to {to_hz} Hz; it needs two points and a top above 0"
        )));
    }
    let n = (points - 1) as f64;
    Ok((0..points).map(|k| to_hz * k as f64 / n).collect())
}

/// `net` on the grid `freqs`, each `S_ij` interpolated linearly in
/// magnitude and unwrapped phase. Below the network's first frequency it
/// reaches a DC point: the magnitude extrapolated linearly from the first
/// two points (at least 0), the phase the multiple of π nearest the
/// unwrapped phase's linear extrapolation, since S is real at DC. A grid
/// past the network's last frequency is refused.
pub fn resample(net: &Network, freqs: &[f64]) -> Result<Network, Error> {
    let src = net.freqs();
    let last = *src.last().expect("a network has a frequency");
    if let Some(f) = freqs.iter().find(|f| **f > last) {
        return Err(Error::invalid(format!(
            "{f} Hz is past the network's last frequency, {last} Hz"
        )));
    }
    if src[0] > 0.0 && src.len() < 2 && freqs.iter().any(|f| *f < src[0]) {
        return Err(Error::invalid(
            "a network of one frequency can't be extrapolated to DC",
        ));
    }
    let n = net.ports();
    let mut out: Vec<crate::Mat> = vec![crate::Mat::zeros(n); freqs.len()];
    for i in 0..n {
        for j in 0..n {
            let (fs, mag, ph) = polar_trace(src, &net.trace(i, j));
            for (k, f) in freqs.iter().enumerate() {
                out[k][(i, j)] = interpolate(&fs, &mag, &ph, *f);
            }
        }
    }
    Network::new(freqs.to_vec(), net.z0().to_vec(), out)
}

/// A trace's grid, magnitudes and unwrapped phases, with a DC point first
/// when the grid has none.
fn polar_trace(src: &[f64], t: &[C64]) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let mut mag: Vec<f64> = t.iter().map(|v| v.abs()).collect();
    let mut ph = Vec::with_capacity(t.len());
    for (k, v) in t.iter().enumerate() {
        let a = v.arg();
        if k == 0 {
            ph.push(a);
        } else {
            let prev: f64 = ph[k - 1];
            let mut d = a - t[k - 1].arg();
            let tau = 2.0 * std::f64::consts::PI;
            while d > std::f64::consts::PI {
                d -= tau;
            }
            while d <= -std::f64::consts::PI {
                d += tau;
            }
            ph.push(prev + d);
        }
    }
    let mut fs = src.to_vec();
    if src[0] > 0.0 && src.len() >= 2 {
        let r = src[0] / (src[1] - src[0]);
        let m0 = (mag[0] + (mag[0] - mag[1]) * r).max(0.0);
        let p = ph[0] + (ph[0] - ph[1]) * r;
        let pi = std::f64::consts::PI;
        let p0 = (p / pi).round() * pi;
        fs.insert(0, 0.0);
        mag.insert(0, m0);
        ph.insert(0, p0);
    }
    (fs, mag, ph)
}

fn interpolate(fs: &[f64], mag: &[f64], ph: &[f64], f: f64) -> C64 {
    // The first grid point at or above f.
    let k = fs.partition_point(|x| *x < f);
    if k < fs.len() && fs[k] == f {
        return C64::polar(mag[k], ph[k]);
    }
    let (a, b) = (k - 1, k);
    let t = (f - fs[a]) / (fs[b] - fs[a]);
    C64::polar(mag[a] + (mag[b] - mag[a]) * t, ph[a] + (ph[b] - ph[a]) * t)
}

/// A step response sampled at `n·dt`, `n ≥ 0`.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub dt: f64,
    pub values: Vec<f64>,
}

impl Step {
    /// The first time the response crosses `level` going its way,
    /// interpolated linearly between samples.
    pub fn crossing(&self, level: f64) -> Option<f64> {
        let v = &self.values;
        let rising = v.last()? >= v.first()?;
        for k in 1..v.len() {
            let (a, b) = (v[k - 1], v[k]);
            let hit = if rising {
                a < level && b >= level
            } else {
                a > level && b <= level
            };
            if hit {
                return Some(self.dt * ((k - 1) as f64 + (level - a) / (b - a)));
            }
        }
        None
    }
}

impl Step {
    /// The step seen through a linear ramp whose 10–90 % rise is `rise_s`
    /// (ryueda 16.G: a driver's edge): each sample the mean over a window
    /// `rise_s / 0.8` wide centred on it, so a symmetric edge keeps its
    /// 50 % point. Before `t = 0` the step is its first value, after its
    /// last sample its last. A rise of 0 (or less) changes nothing.
    pub fn ramped(&self, rise_s: f64) -> Step {
        let n = self.values.len();
        if rise_s.is_nan() || rise_s <= 0.0 || n < 2 || self.dt <= 0.0 {
            return self.clone();
        }
        let w = rise_s / 0.8;
        let dt = self.dt;
        let v = &self.values;
        // The integral from 0 to each sample, by trapezoids.
        let mut c = Vec::with_capacity(n);
        c.push(0.0);
        for k in 1..n {
            c.push(c[k - 1] + 0.5 * (v[k - 1] + v[k]) * dt);
        }
        let end = (n - 1) as f64 * dt;
        let integral = |t: f64| -> f64 {
            if t <= 0.0 {
                return v[0] * t;
            }
            if t >= end {
                return c[n - 1] + v[n - 1] * (t - end);
            }
            let k = ((t / dt) as usize).min(n - 2);
            let u = t - k as f64 * dt;
            let slope = (v[k + 1] - v[k]) / dt;
            c[k] + v[k] * u + 0.5 * slope * u * u
        };
        let values = (0..n)
            .map(|k| {
                let t = k as f64 * dt;
                (integral(t + w / 2.0) - integral(t - w / 2.0)) / w
            })
            .collect();
        Step { dt, values }
    }
}

/// An edge's measures (ryueda 16.G): the step from `start` towards `end`,
/// its 10, 50 and 90 % crossings (seconds), and its furthest past `end`
/// after the 50 % crossing (`peak`) and back towards `start` after that
/// (`ringback`), in the step's own units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub t10: f64,
    pub t50: f64,
    pub t90: f64,
    pub peak: f64,
    pub ringback: f64,
}

impl Edge {
    /// The edge of `s` from `start` to `end`; `None` when `start` and
    /// `end` are equal or the step never reaches half way.
    pub fn of(s: &Step, start: f64, end: f64) -> Option<Edge> {
        let span = end - start;
        if span == 0.0 || span.is_nan() || s.values.len() < 2 {
            return None;
        }
        // Progress towards `end`, 0 at `start` and 1 at `end`.
        let p: Vec<f64> = s.values.iter().map(|v| (v - start) / span).collect();
        let cross = |level: f64| -> Option<(usize, f64)> {
            for k in 1..p.len() {
                let (a, b) = (p[k - 1], p[k]);
                if a < level && b >= level {
                    return Some((k, s.dt * ((k - 1) as f64 + (level - a) / (b - a))));
                }
            }
            None
        };
        let (k50, t50) = cross(0.5)?;
        let t10 = cross(0.1).map_or(t50, |x| x.1);
        let t90 = cross(0.9).map_or(t50, |x| x.1);
        let (mut kp, mut best) = (k50, p[k50]);
        for (k, x) in p.iter().enumerate().skip(k50) {
            if *x > best {
                (kp, best) = (k, *x);
            }
        }
        let back = p[kp..].iter().copied().fold(best, f64::min);
        let value = |x: f64| start + x * span;
        Some(Edge {
            t10,
            t50,
            t90,
            peak: value(best),
            ringback: value(back),
        })
    }
}

/// The step response of a trace on the grid `k·df`, `k = 0..N`, from DC.
pub fn step(trace: &[C64], df: f64) -> Result<Step, Error> {
    let n = trace.len();
    if n < 2 || df.is_nan() || df <= 0.0 {
        return Err(Error::invalid("a step response needs two points from DC"));
    }
    let m = (8 * n).next_power_of_two();
    let mut x = vec![C64::ZERO; m];
    let last = (n - 1) as f64;
    for (k, v) in trace.iter().enumerate() {
        let w = 0.5 * (1.0 + ryu_math::cos(std::f64::consts::PI * k as f64 / last));
        let v = if k == 0 { C64::real(v.re) } else { *v };
        x[k] = v.scale(w);
        if k > 0 {
            x[m - k] = x[k].conj();
        }
    }
    ifft(&mut x);
    let half = m / 2;
    let mut acc = 0.0;
    for v in &x[half..] {
        acc += v.re;
    }
    // Each sample's half belongs before its time and half after
    // (the trapezoid rule), so a symmetric edge crosses half at its centre.
    let mut values = Vec::with_capacity(half);
    for v in &x[..half] {
        values.push(acc + v.re / 2.0);
        acc += v.re;
    }
    Ok(Step {
        dt: 1.0 / (m as f64 * df),
        values,
    })
}

/// The 10–90 % rise time a band of `points` to `to_hz` resolves: the step
/// of an ideal through under the window, delayed by a quarter of the
/// time span so all of its edge falls at positive times.
pub fn rise_time(to_hz: f64, points: usize) -> Result<f64, Error> {
    let f = uniform(to_hz, points)?;
    let through: Vec<C64> = (0..points)
        .map(|k| C64::polar(1.0, -std::f64::consts::FRAC_PI_2 * (k % 4) as f64))
        .collect();
    let s = step(&through, f[1])?;
    let (a, b) = (s.crossing(0.1), s.crossing(0.9));
    Ok(b.zip(a).map(|(b, a)| b - a).unwrap_or(f64::NAN))
}

/// The impedance a port sees over time, from its reflection's step:
/// `Z = z0·(1 + ρ)/(1 − ρ)`, an open read as [`OPEN_OHMS`] and a short as
/// 0. `net` must be on a uniform grid from DC. Times are round trips.
pub fn tdr(net: &Network, port: usize) -> Result<Step, Error> {
    net.check_port(port)?;
    let df = grid_step(net)?;
    let z0 = net.z0()[port];
    let mut s = step(&net.trace(port, port), df)?;
    for v in &mut s.values {
        let r = *v;
        *v = if r >= 1.0 {
            OPEN_OHMS
        } else if r <= -1.0 {
            0.0
        } else {
            (z0 * (1.0 + r) / (1.0 - r)).min(OPEN_OHMS)
        };
    }
    Ok(s)
}

/// The step through from port `from` to port `to`: TDT.
pub fn tdt(net: &Network, to: usize, from: usize) -> Result<Step, Error> {
    net.check_port(to)?;
    net.check_port(from)?;
    step(&net.trace(to, from), grid_step(net)?)
}

/// The delay through: the time the TDT crosses half its final value.
pub fn delay(t: &Step) -> Option<f64> {
    let end = *t.values.last()?;
    t.crossing(end / 2.0)
}

fn grid_step(net: &Network) -> Result<f64, Error> {
    let f = net.freqs();
    if f.len() < 2 || f[0] != 0.0 {
        return Err(Error::invalid(
            "the time domain needs a uniform grid from DC",
        ));
    }
    let df = f[1];
    let n = (f.len() - 1) as f64;
    let top = f[f.len() - 1];
    if f.iter().enumerate().any(|(k, x)| *x != top * k as f64 / n) {
        return Err(Error::invalid(
            "the time domain needs a uniform grid from DC",
        ));
    }
    Ok(df)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connect::connect;
    use crate::elements::{Abcd, termination};

    fn line(freqs: &[f64], zc: f64, delay: f64) -> Network {
        Network::from_fn(freqs, &[50.0, 50.0], |f| {
            Abcd::line(
                C64::real(zc),
                C64::new(0.0, 2.0 * std::f64::consts::PI * f * delay),
            )
            .to_s(50.0)
        })
        .unwrap()
    }

    #[test]
    fn a_pure_delay_crosses_half_at_its_delay() {
        let f = uniform(20e9, 2001).unwrap();
        let l = line(&f, 50.0, 1.234e-9);
        let t = tdt(&l, 1, 0).unwrap();
        assert!(
            (delay(&t).unwrap() - 1.234e-9).abs() < 1e-13,
            "{:?}",
            delay(&t)
        );
        assert!((t.values.last().unwrap() - 1.0).abs() < 1e-9);
    }

    /// ryueda 16.G: a ramp keeps a symmetric edge's half and widens its
    /// 10–90 % rise to about the root sum of squares of the two.
    #[test]
    fn ramped_keeps_its_half_and_widens_by_its_rise() {
        let f = uniform(20e9, 2001).unwrap();
        let t = tdt(&line(&f, 50.0, 1e-9), 1, 0).unwrap();
        let band = Edge::of(&t, 0.0, 1.0).unwrap();
        for rise in [100e-12, 300e-12, 1e-9] {
            let r = t.ramped(rise);
            let e = Edge::of(&r, 0.0, 1.0).unwrap();
            assert!((e.t50 - 1e-9).abs() < 1e-13, "{rise}: {}", e.t50);
            let b = band.t90 - band.t10;
            let want = ryu_math::sqrt(rise * rise + b * b);
            let got = e.t90 - e.t10;
            assert!(
                (got - want).abs() < 0.05 * want,
                "{rise}: {got} against {want}"
            );
        }
        assert_eq!(t.ramped(0.0), t);
    }

    /// A step that rings: its peak, ringback and crossings as built.
    #[test]
    fn an_edge_of_a_known_ring() {
        let values = vec![0.0, 0.0, 0.4, 1.2, 0.9, 1.05, 1.0, 1.0];
        let s = Step { dt: 1.0, values };
        let e = Edge::of(&s, 0.0, 1.0).unwrap();
        assert!((e.t10 - 1.25).abs() < 1e-12, "{}", e.t10);
        assert!((e.t50 - 2.125).abs() < 1e-12, "{}", e.t50);
        assert!((e.t90 - 2.625).abs() < 1e-12, "{}", e.t90);
        assert_eq!((e.peak, e.ringback), (1.2, 0.9));
        // Falling, the same measures mirrored.
        let down = Step {
            dt: 1.0,
            values: s.values.iter().map(|v| 1.0 - v).collect(),
        };
        let d = Edge::of(&down, 1.0, 0.0).unwrap();
        assert!((d.t50 - e.t50).abs() < 1e-12);
        assert!((d.peak - (1.0 - 1.2)).abs() < 1e-12 && (d.ringback - 0.1).abs() < 1e-12);
        assert!(Edge::of(&s, 0.0, 5.0).is_none(), "never half way");
        assert!(Edge::of(&s, 1.0, 1.0).is_none());
    }

    /// ryueda 16.G: a 50 Ω line from a 25 Ω source into an open: the far
    /// end steps to 4/3 of the source's swing, then 8/9, as the bounce
    /// diagram gives.
    #[test]
    fn a_lattice_diagram() {
        let f = uniform(20e9, 2001).unwrap();
        let tau = 1e-9;
        let (zs, zl) = (25.0, 1e9);
        let l = line(&f, 50.0, tau).renormalize(&[zs, zl]).unwrap();
        let mut t = tdt(&l, 1, 0).unwrap();
        let k = ryu_math::sqrt(zl / zs) / 2.0;
        for v in &mut t.values {
            *v *= k;
        }
        let at = |x: f64| t.values[(x / t.dt) as usize];
        assert!(
            (at(2.0 * tau) - 4.0 / 3.0).abs() < 1e-3,
            "{}",
            at(2.0 * tau)
        );
        assert!(
            (at(4.0 * tau) - 8.0 / 9.0).abs() < 1e-3,
            "{}",
            at(4.0 * tau)
        );
        let e = Edge::of(&t, 0.0, *t.values.last().unwrap()).unwrap();
        // Half the final value is crossed on the way to 4/3: inside the
        // first edge, a little before its middle.
        assert!(e.t50 < tau && tau - e.t50 < 2e-11, "{}", e.t50);
        assert!((e.peak - 4.0 / 3.0).abs() < 2e-2, "{}", e.peak);
    }

    #[test]
    fn the_rise_time_is_the_windows() {
        // The raised cosine's 10–90 % rise is about 0.98 over the band.
        let r = rise_time(20e9, 2001).unwrap();
        assert!((r * 20e9 - 0.978).abs() < 0.001, "{r}");
    }

    #[test]
    fn a_sixty_ohm_line_reads_sixty_ohms_until_its_round_trip() {
        let f = uniform(20e9, 2001).unwrap();
        let tau = 5e-10;
        let l = line(&f, 60.0, tau);
        let load = Network::from_fn(&f, &[50.0], |_| termination(C64::real(50.0), 50.0)).unwrap();
        let one = connect(&l, 1, &load, 0).unwrap();
        let z = tdr(&one, 0).unwrap();
        let at = |t: f64| z.values[(t / z.dt) as usize];
        assert!((at(tau) - 60.0).abs() < 0.3, "{}", at(tau));
        assert!((at(4.0 * tau) - 50.0).abs() < 0.1, "{}", at(4.0 * tau));
    }

    #[test]
    fn an_open_and_a_short_read_at_their_limits() {
        let f = uniform(1e9, 101).unwrap();
        let open = Network::from_fn(&f, &[50.0], |_| crate::Mat::diag(&[C64::ONE])).unwrap();
        let short = Network::from_fn(&f, &[50.0], |_| crate::Mat::diag(&[-C64::ONE])).unwrap();
        assert!(*tdr(&open, 0).unwrap().values.last().unwrap() > 1e6);
        assert!(tdr(&short, 0).unwrap().values.last().unwrap().abs() < 1e-6);
    }

    #[test]
    fn resampling_a_delay_keeps_its_phase_and_finds_dc() {
        let coarse: Vec<f64> = (1..=200).map(|k| k as f64 * 5e7).collect();
        let l = line(&coarse, 50.0, 3e-10);
        let fine = uniform(1e10, 1001).unwrap();
        let r = resample(&l, &fine).unwrap();
        let want = line(&fine, 50.0, 3e-10);
        for (a, b) in r.s().iter().zip(want.s()) {
            assert!((a[(1, 0)] - b[(1, 0)]).abs() < 1e-9);
        }
        assert!(resample(&l, &uniform(2e10, 11).unwrap()).is_err());
    }

    #[test]
    fn the_time_domain_needs_a_uniform_grid_from_dc() {
        let l = line(&[1e9, 2e9], 50.0, 1e-10);
        assert!(tdt(&l, 1, 0).is_err());
    }
}
