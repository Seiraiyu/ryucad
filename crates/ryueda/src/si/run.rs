//! A channel run (ryueda 12.D): its network on its band, closed by its
//! terminations (each port's reference renormalized to its end's
//! impedance), seen in mixed mode for a pair; its TDR (impedance along
//! the path, one way) and TDT (the delay through, each half's for a pair);
//! and the findings judged from them. Values are rounded once: ohms to the
//! milliohm, decibels to the hundredth, times to the picosecond, lengths
//! to the nanometre.
//!
//! Under a drive (ryueda 16.G) the run also takes the far end's waveform:
//! the drive's step through its impedance, along the channel, into `to`'s
//! termination, ramped by its rise, with its settled levels from the DC
//! point exactly; volts are rounded to the millivolt and slopes to the
//! thousandth of a volt a nanosecond.

use super::build::{Along, Built};
use super::channel::{Channel, Driven, db, quantity};
use crate::board::drc::{Finding, finding};
use crate::error::{Code, Error, Result};
use crate::fault::Severity;
use ryu_doc::units::Dim;
use ryu_si::Network;
use ryu_si::time::{Edge, Step, delay, rise_time, tdr, tdt};
use serde_json::{Value, json};

/// What a run gives besides its findings.
#[derive(Clone, Debug)]
pub struct Ran {
    /// The single-ended network, ports in then out, closed by the
    /// terminations.
    pub network: Network,
    /// A pair's mixed-mode network: differential in, out, then common.
    pub mixed: Option<Network>,
    /// The impedance the TDR reads, one way, sampled every `dt`.
    pub profile: Step,
    pub rise_s: f64,
    /// The delay through (the `p` half's for a pair), and each half's.
    pub delays: Vec<Option<f64>>,
    pub to_hz: f64,
    /// The far end's waveform under the channel's drive, when it has one.
    pub far: Option<Far>,
}

/// The far end's waveform under a drive (ryueda 16.G).
#[derive(Clone, Debug)]
pub struct Far {
    /// Volts at the far end, from the drive's step (its 50 % point at
    /// `t = 0`).
    pub step: Step,
    /// Its edge from `base_v` to `top_v`; `None` when it never reaches
    /// half way.
    pub edge: Option<Edge>,
    /// The far end's settled high and low, volts, from the DC point.
    pub top_v: f64,
    pub base_v: f64,
    /// The drive's swing, volts.
    pub swing_v: f64,
    /// The drive's rise is under the band's own, which the run is held
    /// to: the edge is the band's, not the drive's.
    pub rise_limited: bool,
}

impl Far {
    /// The 50 % crossing's time after the driver's, seconds.
    pub fn flight_s(&self) -> Option<f64> {
        self.edge.map(|e| e.t50)
    }

    /// The 10 to 90 % slope, volts a nanosecond; `None` without an edge
    /// or with a vertical one.
    pub fn slope_v_per_ns(&self) -> Option<f64> {
        let e = self.edge?;
        let dt = e.t90 - e.t10;
        (dt > 0.0).then(|| 0.8 * (self.top_v - self.base_v).abs() / (dt * 1e9))
    }
}

/// The far end of a single-ended `closed` network (ports in, then out,
/// referenced to the drive's impedance and `to`'s termination) under `d`:
/// `swing · S21 · √(z_to / z_from) / 2`, offset by the settled low.
fn far(closed: &Network, built: &Built, d: &Driven, band_rise: f64) -> Result<Far> {
    let gain = ryu_math::sqrt(built.z_to / built.z_from) / 2.0;
    // The DC point exactly: a lossless path's is the divider
    // `z_to / (z_from + z_to)`.
    let dc = closed.s()[0][(1, 0)].re * gain;
    let t = tdt(closed, 1, 0).map_err(|e| si_error(e, None))?;
    let base_v = d.low * dc;
    let top_v = (d.low + d.swing) * dc;
    let rise_limited = d.rise < band_rise;
    let mut step = if rise_limited { t } else { t.ramped(d.rise) };
    for v in &mut step.values {
        *v = base_v + d.swing * gain * *v;
    }
    let edge = Edge::of(&step, base_v, top_v);
    Ok(Far {
        step,
        edge,
        top_v,
        base_v,
        swing_v: d.swing,
        rise_limited,
    })
}

/// `x` to the thousandth, divided rather than multiplied back so that
/// `1.65` reads `1.65`.
fn thousandths(x: f64) -> f64 {
    let r = (x * 1e3).round() / 1e3;
    if r == 0.0 { 0.0 } else { r }
}

/// Volts to the millivolt.
pub fn volts(x: f64) -> f64 {
    thousandths(x)
}

fn round(x: f64, grid: f64) -> f64 {
    let r = (x / grid).round() * grid;
    if r == 0.0 { 0.0 } else { r }
}

pub fn ohms(x: f64) -> f64 {
    round(x, 1e-3)
}

pub fn decibels(x: f64) -> f64 {
    round(x, 1e-2)
}

pub fn ps(x: f64) -> f64 {
    let r = (x * 1e12).round();
    if r == 0.0 { 0.0 } else { r }
}

fn loss_db(c: ryu_si::C64) -> f64 {
    let m = c.abs();
    if m == 0.0 { f64::INFINITY } else { -c.db() }
}

/// The network `built` gives on `freqs`, against 50 Ω: what is cached.
pub fn network(built: &Built, freqs: &[f64]) -> Result<Network> {
    ryu_si::channel::build(&built.elements, freqs, 50.0).map_err(|e| si_error(e, None))
}

/// A `ryu_si` refusal as ryueda's, naming the channel.
pub fn si_error(e: ryu_si::Error, channel: Option<&str>) -> Error {
    let code = match &e {
        ryu_si::Error::Singular { .. } => Code::SiSingular,
        ryu_si::Error::CapExceeded { .. } => Code::SiCapExceeded,
        ryu_si::Error::Cancelled => Code::Cancelled,
        _ => Code::SiNetworkInvalid,
    };
    let mut err = Error::new(code, e.to_string());
    if let Some(c) = channel {
        err = err.with("channel", c);
    }
    match e {
        ryu_si::Error::Singular { freq } => err.with("freq_hz", freq),
        ryu_si::Error::CapExceeded { cap, limit } => err.with("cap", cap).with("limit", limit),
        ryu_si::Error::Invalid { message } => err.with("reason", message),
        _ => err,
    }
}

/// The run of a network closed by `built`'s terminations, and its far
/// end's waveform under `drive`.
pub fn ran(
    built: &Built,
    net: &Network,
    to_hz: f64,
    points: usize,
    drive: Option<&Driven>,
) -> Result<Ran> {
    let k = net.ports() / 2;
    let z: Vec<f64> = (0..net.ports())
        .map(|p| if p < k { built.z_from } else { built.z_to })
        .collect();
    let closed = net.renormalize(&z).map_err(|e| si_error(e, None))?;
    let mixed = if k == 2 {
        Some(ryu_si::mixed::mixed_mode(&closed, &[(0, 1), (2, 3)]).map_err(|e| si_error(e, None))?)
    } else {
        None
    };
    let seen = mixed.as_ref().unwrap_or(&closed);
    let mut profile = tdr(seen, 0).map_err(|e| si_error(e, None))?;
    // Round trips to one way.
    profile.dt /= 2.0;
    let mut delays = Vec::new();
    for (to, from) in (0..k).map(|c| (k + c, c)) {
        let t = tdt(&closed, to, from).map_err(|e| si_error(e, None))?;
        // `None` when the step never crosses half its final value (no
        // transmission through the band): reported, never a NaN.
        delays.push(delay(&t));
    }
    let rise_s = rise_time(to_hz, points).map_err(|e| si_error(e, None))?;
    // A drive is single-ended: a pair's channel takes none.
    let far = match drive {
        Some(d) if k == 1 => Some(far(&closed, built, d, rise_s)?),
        _ => None,
    };
    Ok(Ran {
        network: closed,
        mixed,
        profile,
        rise_s,
        delays,
        to_hz,
        far,
    })
}

/// Where one-way time `t` lies along the path: nanometres from its first
/// end, and the segment.
pub fn locate(along: &[Along], t: f64) -> (f64, String) {
    for a in along {
        if t < a.start_s + a.delay_s || std::ptr::eq(a, along.last().expect("one")) {
            let f = if a.delay_s > 0.0 {
                ((t - a.start_s) / a.delay_s).clamp(0.0, 1.0)
            } else {
                0.0
            };
            return (a.start_nm + f * a.len_nm, a.segment.clone());
        }
    }
    (0.0, String::new())
}

/// A stretch of the TDR off its target.
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    pub at_nm: i64,
    pub length_nm: i64,
    pub ohms: f64,
    pub segment: String,
}

/// The stretches of the profile, over the path, off `target` by more than
/// `tol` (a fraction) for at least the rise time.
pub fn stretches(r: &Ran, along: &[Along], target: f64, tol: f64) -> Vec<Stretch> {
    let total = along.last().map_or(0.0, |a| a.start_s + a.delay_s);
    let dt = r.profile.dt;
    let last = ((total / dt) as usize).min(r.profile.values.len());
    let off = |z: f64| (z - target).abs() > tol * target;
    let mut out = Vec::new();
    let mut k = 0;
    while k < last {
        if !off(r.profile.values[k]) {
            k += 1;
            continue;
        }
        let start = k;
        let mut worst = k;
        while k < last && off(r.profile.values[k]) {
            if (r.profile.values[k] - target).abs() > (r.profile.values[worst] - target).abs() {
                worst = k;
            }
            k += 1;
        }
        // One way: the rise resolves half of it in each direction.
        if (k - start) as f64 * dt * 2.0 >= r.rise_s {
            let (a, _) = locate(along, start as f64 * dt);
            let (b, _) = locate(along, k as f64 * dt);
            let (_, seg) = locate(along, worst as f64 * dt);
            out.push(Stretch {
                at_nm: (a + 0.5) as i64,
                length_nm: (b - a + 0.5) as i64,
                ohms: ohms(r.profile.values[worst]),
                segment: seg,
            });
        }
    }
    out
}

/// The run's findings: impedance stretches, return and insertion loss
/// past the channel's limits, stubs resonating in the band, a pair's
/// skew, segments outside their models' ranges.
/// What a run is judged against besides its channel's limits: the
/// impedance target (ohms, differential for a pair) and tolerance, and a
/// pair's skew rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Judged {
    pub target: Option<f64>,
    pub tol_ppm: i64,
    pub skew_max_nm: Option<i64>,
}

pub fn judge(
    board: &str,
    cid: &str,
    ch: &Channel,
    built: &Built,
    r: &Ran,
    j: Judged,
) -> Vec<Finding> {
    let Judged {
        target,
        tol_ppm,
        skew_max_nm,
    } = j;
    let me = format!("{board}:channel/{cid}");
    let mut out = Vec::new();
    let refs = |seg: &str| {
        let mut v = vec![me.clone()];
        if seg.starts_with("track/") || seg.starts_with("via/") {
            v.push(format!("{board}:{seg}"));
        }
        v
    };
    if let Some(t) = target {
        for s in stretches(r, &built.along, t, tol_ppm as f64 / 1e6) {
            out.push(finding(
                Code::SiImpedance,
                Severity::Error,
                board,
                refs(&s.segment),
                format!(
                    "channel {cid} reads {} ohm over {} nm at {} nm along its path ({}), off its {} ohm target by more than {} %",
                    s.ohms,
                    s.length_nm,
                    s.at_nm,
                    s.segment,
                    ohms(t),
                    tol_ppm as f64 / 1e4
                ),
                json!({"channel": me, "at_nm": s.at_nm, "length_nm": s.length_nm,
                       "ohms": s.ohms, "target_ohms": ohms(t), "tolerance_ppm": tol_ppm,
                       "segment": s.segment}),
            ));
        }
    }
    let seen = r.mixed.as_ref().unwrap_or(&r.network);
    let k = seen.ports() / if r.mixed.is_some() { 4 } else { 2 };
    let out_port = k;
    let check = |list: &Vec<super::channel::LossLimit>,
                 code: Code,
                 entry: (usize, usize),
                 at_least: bool,
                 out: &mut Vec<Finding>| {
        for l in list {
            let (Some(to), Some(limit)) = (quantity(&l.to, Dim::FREQUENCY), db(&l.db)) else {
                continue;
            };
            let mut worst: Option<(f64, f64)> = None;
            for (f, m) in seen.freqs().iter().zip(seen.s()) {
                if *f == 0.0 || *f > to {
                    continue;
                }
                let v = decibels(loss_db(m[entry]));
                let bad = if at_least { v < limit } else { v > limit };
                let worse = worst.is_none_or(|(_, w)| if at_least { v < w } else { v > w });
                if bad && worse {
                    worst = Some((*f, v));
                }
            }
            if let Some((f, v)) = worst {
                let what = if at_least { "return" } else { "insertion" };
                out.push(finding(
                    code,
                    Severity::Error,
                    board,
                    vec![me.clone()],
                    format!(
                        "channel {cid}'s {what} loss is {v} dB at {f} Hz, past its {limit} dB up to {to} Hz"
                    ),
                    json!({"channel": me, "freq_hz": f, "db": v, "limit_db": limit, "to_hz": to}),
                ));
            }
        }
    };
    check(
        &ch.limits.return_loss,
        Code::SiReturnLoss,
        (0, 0),
        true,
        &mut out,
    );
    check(
        &ch.limits.insertion_loss,
        Code::SiInsertionLoss,
        (out_port, 0),
        false,
        &mut out,
    );
    for s in &built.stubs {
        if s.resonance_hz <= r.to_hz {
            out.push(finding(
                Code::SiStub,
                Severity::Error,
                board,
                refs(&s.segment),
                format!(
                    "channel {cid}'s stub at {} ({} nm) resonates at {} Hz, inside its band to {} Hz",
                    s.segment,
                    (s.len_nm + 0.5) as i64,
                    s.resonance_hz.round(),
                    r.to_hz
                ),
                json!({"channel": me, "resonance_hz": s.resonance_hz.round(),
                       "length_nm": (s.len_nm + 0.5) as i64, "segment": s.segment,
                       "to_hz": r.to_hz}),
            ));
        }
    }
    if let (Some(max_nm), [dp, dn]) = (skew_max_nm, r.delays.as_slice()) {
        let max = super::build::delay_of(max_nm as f64, built.eeff);
        match (dp, dn) {
            (Some(dp), Some(dn)) => {
                let skew = (dp - dn).abs();
                if ps(skew) > ps(max) {
                    out.push(finding(
                        Code::SiSkew,
                        Severity::Error,
                        board,
                        vec![me.clone()],
                        format!(
                            "channel {cid}'s halves arrive {} ps apart, past its pair's skew of {max_nm} nm ({} ps)",
                            ps(skew),
                            ps(max)
                        ),
                        json!({"channel": me, "skew_ps": ps(skew), "max_ps": ps(max), "max_nm": max_nm}),
                    ));
                }
            }
            // A half whose delay can't be measured can't be held to the
            // rule: a finding, never a skip.
            _ => out.push(finding(
                Code::SiSkew,
                Severity::Error,
                board,
                vec![me.clone()],
                format!(
                    "channel {cid}'s skew can't be measured: a half's TDT never reaches half its final value, so its pair's skew of {max_nm} nm can't be judged"
                ),
                json!({"channel": me, "max_ps": ps(max), "max_nm": max_nm, "reason": "no_delay"}),
            )),
        }
    }
    for o in &built.out_of_range {
        out.push(finding(
            Code::SiOutOfRange,
            Severity::Warning,
            board,
            refs(&o.segment),
            format!(
                "channel {cid}'s {} is outside the {} model's range ({}); it ran with it flagged",
                o.segment, o.model, o.range
            ),
            json!({"channel": me, "segment": o.segment, "model": o.model, "range": o.range}),
        ));
    }
    if let Some(f) = &r.far {
        driven(board, cid, &me, ch, f, &mut out);
    }
    if r.far.as_ref().is_some_and(|f| f.rise_limited) {
        let range = format!("rise ≥ {} ps", ps(r.rise_s));
        out.push(finding(
            Code::SiOutOfRange,
            Severity::Warning,
            board,
            vec![me.clone()],
            format!(
                "channel {cid}'s drive rises faster than its band resolves ({range}, to {} Hz): its far end was judged at the band's rise; widen the band to see the drive's edge",
                r.to_hz
            ),
            json!({"channel": me, "segment": "drive", "model": "band", "range": range}),
        ));
    }
    out
}

/// A driven far end's measures (ryueda 16.G, Q2444): overshoot and
/// undershoot in millionths of the settled step, top and base in
/// millionths of the drive's swing, flight in picoseconds, slope in volts
/// a nanosecond to the thousandth; `None` where there is no edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measures {
    pub overshoot_ppm: Option<i64>,
    pub undershoot_ppm: Option<i64>,
    pub top_ppm: i64,
    pub base_ppm: i64,
    pub flight_ps: Option<f64>,
    pub slope_v_per_ns: Option<f64>,
}

fn ppm(x: f64) -> i64 {
    (x * 1e6).round() as i64
}

impl Far {
    pub fn measures(&self) -> Measures {
        let step = self.top_v - self.base_v;
        let of_step = |x: f64| (step != 0.0).then(|| ppm(x / step).max(0));
        Measures {
            overshoot_ppm: self.edge.and_then(|e| of_step(e.peak - self.top_v)),
            undershoot_ppm: self.edge.and_then(|e| of_step(self.top_v - e.ringback)),
            top_ppm: ppm(self.top_v / self.swing_v),
            base_ppm: ppm(self.base_v / self.swing_v),
            flight_ps: self.flight_s().map(ps),
            slope_v_per_ns: self.slope_v_per_ns().map(thousandths),
        }
    }
}

/// The driven limits' findings: each limit judged on `f`'s measures. A
/// linear channel's falling edge mirrors its rising one, so one figure
/// judges both. Flight and slope without an edge are findings with
/// `reason: "no_edge"`, never a skip.
fn driven(board: &str, cid: &str, me: &str, ch: &Channel, f: &Far, out: &mut Vec<Finding>) {
    let l = &ch.limits;
    let m = f.measures();
    let mut push = |code: Code, what: String, details: Value| {
        let mut d = json!({"channel": me});
        for (k, v) in details.as_object().expect("an object") {
            d[k] = v.clone();
        }
        out.push(finding(
            code,
            Severity::Error,
            board,
            vec![me.to_owned()],
            format!("channel {cid}'s far end {what} (either edge)"),
            d,
        ));
    };
    let over = |measured: Option<i64>, limit: Option<i64>, at_most: bool| match (measured, limit) {
        (Some(v), Some(l)) if (at_most && v > l) || (!at_most && v < l) => Some((v, l)),
        _ => None,
    };
    if let Some((v, lim)) = over(m.overshoot_ppm, l.overshoot_max_ppm, true) {
        push(
            Code::SiOvershoot,
            format!("overshoots its top by {v} ppm of its step, past its {lim} ppm"),
            json!({"measured": v, "limit": lim, "unit": "ppm"}),
        );
    }
    if let Some((v, lim)) = over(m.undershoot_ppm, l.undershoot_max_ppm, true) {
        push(
            Code::SiUndershoot,
            format!("rings back under its top by {v} ppm of its step, past its {lim} ppm"),
            json!({"measured": v, "limit": lim, "unit": "ppm"}),
        );
    }
    if let Some((v, lim)) = over(Some(m.top_ppm), l.top_min_ppm, false) {
        push(
            Code::SiSignalTop,
            format!("settles at {v} ppm of the drive's swing, under its top of {lim} ppm"),
            json!({"measured": v, "limit": lim, "unit": "ppm"}),
        );
    }
    if let Some((v, lim)) = over(Some(m.base_ppm), l.base_max_ppm, true) {
        push(
            Code::SiSignalBase,
            format!("settles low at {v} ppm of the drive's swing, over its base of {lim} ppm"),
            json!({"measured": v, "limit": lim, "unit": "ppm"}),
        );
    }
    if let Some(lim) = l
        .flight_max
        .as_deref()
        .and_then(|t| quantity(t, Dim::TIME))
        .map(ps)
    {
        match m.flight_ps {
            Some(v) if v > lim => push(
                Code::SiFlightTime,
                format!(
                    "crosses half its step {v} ps after the driver, past its flight of {lim} ps"
                ),
                json!({"measured": v, "limit": lim, "unit": "ps"}),
            ),
            Some(_) => {}
            None => push(
                Code::SiFlightTime,
                format!(
                    "never crosses half its settled step, so its flight of {lim} ps can't be met"
                ),
                json!({"limit": lim, "unit": "ps", "reason": "no_edge"}),
            ),
        }
    }
    if let Some(lim) = l.slope_min_v_per_ns.as_deref().and_then(db) {
        match m.slope_v_per_ns {
            Some(v) if v < lim => push(
                Code::SiSlope,
                format!("rises {v} V/ns from 10 to 90 %, under its slope of {lim} V/ns"),
                json!({"measured": v, "limit": lim, "unit": "V/ns"}),
            ),
            Some(_) => {}
            None => push(
                Code::SiSlope,
                format!(
                    "never rises from 10 to 90 % of its settled step, so its slope of {lim} V/ns can't be met"
                ),
                json!({"limit": lim, "unit": "V/ns", "reason": "no_edge"}),
            ),
        }
    }
}

/// The run's answer: its band, segments, stubs, TDR and TDT, losses.
pub fn answer(built: &Built, r: &Ran, target: Option<f64>, tol_ppm: i64) -> Value {
    let seen = r.mixed.as_ref().unwrap_or(&r.network);
    let k = if r.mixed.is_some() {
        1
    } else {
        seen.ports() / 2
    };
    let rl: Vec<f64> = seen.s().iter().map(|m| loss_db(m[(0, 0)])).collect();
    let il: Vec<f64> = seen.s().iter().map(|m| loss_db(m[(k, 0)])).collect();
    let worst_rl = seen
        .freqs()
        .iter()
        .zip(&rl)
        .filter(|(f, _)| **f > 0.0)
        .min_by(|a, b| a.1.total_cmp(b.1).then(a.0.total_cmp(b.0)));
    let total = built.along.last().map_or(0.0, |a| a.start_s + a.delay_s);
    let n = ((total / r.profile.dt) as usize).min(r.profile.values.len());
    let path: Vec<f64> = r.profile.values[..n.max(1).min(r.profile.values.len())].to_vec();
    let (lo, hi) = path
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), z| {
            (a.min(*z), b.max(*z))
        });
    let mut tdr = json!({
        "mode": if r.mixed.is_some() { "differential" } else { "single" },
        "min_ohms": ohms(lo),
        "max_ohms": ohms(hi),
        "tolerance_ppm": tol_ppm,
    });
    if let Some(t) = target {
        tdr["target_ohms"] = json!(ohms(t));
        tdr["stretches"] = json!(
            stretches(r, &built.along, t, tol_ppm as f64 / 1e6)
                .iter()
                .map(|s| json!({"at_nm": s.at_nm, "length_nm": s.length_nm,
                                "ohms": s.ohms, "segment": s.segment}))
                .collect::<Vec<_>>()
        );
    }
    let mut tdt = json!({"delay_ps": r.delays[0].map(ps)});
    if let [dp, dn] = r.delays.as_slice() {
        tdt["halves_ps"] = json!([dp.map(ps), dn.map(ps)]);
        if let (Some(dp), Some(dn)) = (dp, dn) {
            tdt["skew_ps"] = json!(ps((dp - dn).abs()));
        }
    }
    let mut notes = built.notes.clone();
    if r.delays.iter().any(Option::is_none) {
        notes.push(
            "a TDT never reaches half its final value (nothing passes through the band): its delay is null"
                .into(),
        );
    }
    if r.far.as_ref().is_some_and(|f| f.edge.is_none()) {
        notes.push(
            "the far end never reaches half its settled step: its flight and slope are null".into(),
        );
    }
    let mut v = json!({
        "band": {"to_hz": r.to_hz, "points": seen.freqs().len(), "rise_ps": ps(r.rise_s)},
        "terminations": {"from_ohms": built.z_from, "to_ohms": built.z_to},
        "nets": built.nets,
        "segments": built.along.iter().map(|a| json!({
            "segment": a.segment,
            "start_nm": (a.start_nm + 0.5) as i64,
            "length_nm": (a.len_nm + 0.5) as i64,
            "delay_ps": ps(a.delay_s),
        })).collect::<Vec<_>>(),
        "stubs": built.stubs.iter().map(|s| json!({
            "segment": s.segment, "length_nm": (s.len_nm + 0.5) as i64,
            "resonance_hz": s.resonance_hz.round(),
        })).collect::<Vec<_>>(),
        "tdr": tdr,
        "tdt": tdt,
        "loss": {
            "return_db_min": worst_rl.map(|x| decibels(*x.1)),
            "return_db_min_at_hz": worst_rl.map(|x| *x.0),
            "insertion_db_at_top": il.last().map(|x| decibels(*x)),
        },
        "notes": notes,
    });
    if let Some(f) = &r.far {
        let e = f.edge;
        v["far"] = json!({
            "top_v": volts(f.top_v),
            "base_v": volts(f.base_v),
            "peak_v": e.map(|e| volts(e.peak)),
            "ringback_v": e.map(|e| volts(e.ringback)),
            "flight_ps": f.flight_s().map(ps),
            "slope_v_per_ns": f.slope_v_per_ns().map(thousandths),
            "t10_ps": e.map(|e| ps(e.t10)),
            "t90_ps": e.map(|e| ps(e.t90)),
        });
    }
    v
}

/// The run's files: the channel's Touchstone file (single-ended, closed by
/// its terminations), its TDR as CSV, S11 and S21 as CSV, and the plots
/// as SVG, each `{name, text}`. A Touchstone file that can't be written
/// refuses the run's files, never leaves one out.
pub fn files(cid: &str, r: &Ran) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    let n = &r.network;
    let ext = format!("s{}p", n.ports());
    let t = ryu_si::touchstone::write(
        n,
        ryu_si::touchstone::Version::V2,
        &[&format!("ryueda channel {cid}")],
    )
    .map_err(|e| si_error(e, Some(cid)))?;
    out.push(json!({"name": format!("{cid}.{ext}"), "text": t}));
    let seen = r.mixed.as_ref().unwrap_or(n);
    let k = if r.mixed.is_some() {
        1
    } else {
        seen.ports() / 2
    };
    let mut tdr = String::from("time_s,ohms\n");
    for (i, z) in r.profile.values.iter().enumerate() {
        tdr.push_str(&format!("{:?},{:?}\n", i as f64 * r.profile.dt, z));
    }
    out.push(json!({"name": format!("{cid}.tdr.csv"), "text": tdr}));
    let mut s = String::from("freq_hz,s11_db,s21_db\n");
    for (f, m) in seen.freqs().iter().zip(seen.s()) {
        s.push_str(&format!(
            "{:?},{:?},{:?}\n",
            f,
            m[(0, 0)].db(),
            m[(k, 0)].db()
        ));
    }
    out.push(json!({"name": format!("{cid}.s.csv"), "text": s}));
    use ryu_draw::plot::{Axis, Figure, Panel, Trace};
    let axis = |label: &str, unit: &str| Axis {
        label: label.into(),
        unit: unit.into(),
        log: false,
        prefixed: true,
    };
    let fig = Figure {
        title: format!("channel {cid}: TDR"),
        x: axis("time", "s"),
        panels: vec![Panel {
            y: axis("impedance", "Ohm"),
            traces: vec![Trace {
                name: "Z".into(),
                points: r
                    .profile
                    .values
                    .iter()
                    .enumerate()
                    .map(|(i, z)| [i as f64 * r.profile.dt, *z])
                    .collect(),
            }],
        }],
    };
    out.push(json!({"name": format!("{cid}.tdr.svg"), "text": ryu_draw::plot::svg(&fig)}));
    let trace = |name: &str, e: (usize, usize)| Trace {
        name: name.into(),
        points: seen
            .freqs()
            .iter()
            .zip(seen.s())
            .map(|(f, m)| [*f, m[e].db()])
            .collect(),
    };
    let fig = Figure {
        title: format!("channel {cid}: S-parameters"),
        x: axis("frequency", "Hz"),
        panels: vec![Panel {
            y: Axis {
                prefixed: false,
                ..axis("magnitude", "dB")
            },
            traces: vec![trace("S11", (0, 0)), trace("S21", (k, 0))],
        }],
    };
    out.push(json!({"name": format!("{cid}.s.svg"), "text": ryu_draw::plot::svg(&fig)}));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::impedance::{Geometry, Loss};
    use ryu_si::channel::Element;
    use ryu_si::time::uniform;

    fn built(w: &[(f64, f64)]) -> Built {
        let g = Geometry::Microstrip {
            h: 0.2e-3,
            t: 35e-6,
            er: 4.4,
        };
        let mut along = Vec::new();
        let mut elements = Vec::new();
        let (mut nm, mut t) = (0.0, 0.0);
        for (k, (wm, len)) in w.iter().enumerate() {
            let e = Element::Line {
                geometry: g,
                w: *wm,
                len: *len,
                loss: Loss::NONE,
            };
            along.push(Along {
                segment: format!("track/t{k}"),
                start_nm: nm,
                len_nm: len * 1e9,
                start_s: t,
                delay_s: e.delay(),
            });
            nm += len * 1e9;
            t += e.delay();
            elements.push(e);
        }
        Built {
            elements,
            along,
            stubs: Vec::new(),
            out_of_range: Vec::new(),
            pair: None,
            nets: vec!["n".into()],
            z_from: 50.0,
            z_to: 50.0,
            eeff: 3.3,
            files: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn run(b: &Built) -> Ran {
        let f = uniform(20e9, 2001).unwrap();
        ran(b, &network(b, &f).unwrap(), 20e9, 2001, None).unwrap()
    }

    fn drive(impedance: f64, rise: f64, swing: f64, low: f64) -> Driven {
        Driven {
            impedance,
            rise,
            swing,
            low,
        }
    }

    /// `b` run under `d` (its `z_from` the drive's), to 20 GHz.
    fn driven(b: &mut Built, d: Driven) -> Ran {
        b.z_from = d.impedance;
        let f = uniform(20e9, 2001).unwrap();
        ran(b, &network(b, &f).unwrap(), 20e9, 2001, Some(&d)).unwrap()
    }

    /// The line's own impedance, from the TDR half way along it.
    fn line_ohms(r: &Ran, b: &Built) -> f64 {
        let total = b.along.last().unwrap().start_s + b.along.last().unwrap().delay_s;
        r.profile.values[(total / 2.0 / r.profile.dt) as usize]
    }

    #[test]
    fn a_matched_drive_settles_at_half_its_swing() {
        let mut b = built(&[(0.38e-3, 0.05)]);
        let r = driven(&mut b, drive(50.0, 100e-12, 3.3, 0.0));
        let f = r.far.as_ref().unwrap();
        assert_eq!((volts(f.top_v), volts(f.base_v)), (1.65, 0.0));
        let e = f.edge.unwrap();
        // The line is near 50 ohm: under 2 % over the top.
        assert!(e.peak < 1.65 * 1.02 && e.peak >= 1.65, "{e:?}");
        // It arrives after the line's delay, give or take its edge.
        let tau = b.along[0].delay_s;
        assert!((e.t50 - tau).abs() < 20e-12, "{e:?} against {tau}");
        let a = answer(&b, &r, None, 100_000);
        assert_eq!(a["far"]["top_v"], 1.65);
        assert_eq!(a["far"]["flight_ps"], ps(e.t50));
        assert!(!r.far.as_ref().unwrap().rise_limited);
    }

    #[test]
    fn a_drives_low_sets_the_base() {
        let mut b = built(&[(0.38e-3, 0.05)]);
        let r = driven(&mut b, drive(50.0, 100e-12, 3.3, 1.0));
        let f = r.far.as_ref().unwrap();
        assert_eq!((volts(f.base_v), volts(f.top_v)), (0.5, 2.15));
        let first = f.step.values[0];
        assert!((first - 0.5).abs() < 1e-3, "{first}");
        let a = answer(&b, &r, None, 100_000);
        assert_eq!(
            (&a["far"]["base_v"], &a["far"]["top_v"]),
            (&json!(0.5), &json!(2.15))
        );
    }

    #[test]
    fn an_open_end_rings_as_the_lattice_says() {
        let mut b = built(&[(0.38e-3, 0.05)]);
        b.z_to = ryu_si::time::OPEN_OHMS;
        let r = driven(&mut b, drive(25.0, 60e-12, 1.0, 0.0));
        let z = line_ohms(&r, &b);
        // Launched z/(25 + z), doubled at the open end; back at the
        // source it reflects by (25 − z)/(25 + z) and doubles again.
        let peak = 2.0 * z / (25.0 + z);
        let ring = peak * (1.0 + (25.0 - z) / (25.0 + z));
        let f = r.far.as_ref().unwrap();
        assert!((f.top_v - 1.0).abs() < 1e-6, "{}", f.top_v);
        let e = f.edge.unwrap();
        assert!((e.peak - peak).abs() < 0.02 * peak, "{e:?} against {peak}");
        assert!(
            (e.ringback - ring).abs() < 0.03 * ring,
            "{e:?} against {ring}"
        );
        let s = f.slope_v_per_ns().unwrap();
        assert!(s > 0.0);
    }

    #[test]
    fn a_rise_faster_than_the_band_is_flagged() {
        let mut b = built(&[(0.38e-3, 0.05)]);
        let r = driven(&mut b, drive(50.0, 1e-12, 1.0, 0.0));
        assert!(r.far.as_ref().unwrap().rise_limited);
        let ch: Channel = serde_json::from_value(json!({
            "net": "n", "from": {"pads": ["a/1"]}, "to": {"pads": ["b/1"]},
            "drive": {"impedance": "50 ohm", "rise": "1 ps", "swing": "1 V"}
        }))
        .unwrap();
        let j = Judged {
            target: None,
            tol_ppm: 100_000,
            skew_max_nm: None,
        };
        let f = judge("b", "c", &ch, &b, &r, j);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(
            (f[0].code, f[0].severity),
            (Code::SiOutOfRange, Severity::Warning)
        );
        assert_eq!(f[0].details["segment"], "drive");
        assert_eq!(f[0].details["model"], "band");
        assert_eq!(f[0].details["range"], format!("rise ≥ {} ps", ps(r.rise_s)));
    }

    #[test]
    fn each_limit_is_its_finding_at_its_edge() {
        let mut b = built(&[(0.38e-3, 0.05)]);
        b.z_to = ryu_si::time::OPEN_OHMS;
        let r = driven(&mut b, drive(25.0, 60e-12, 1.0, 0.1));
        let m = r.far.as_ref().unwrap().measures();
        let (os, us) = (m.overshoot_ppm.unwrap(), m.undershoot_ppm.unwrap());
        let (fl, sl) = (m.flight_ps.unwrap(), m.slope_v_per_ns.unwrap());
        assert!(os > 200_000 && us > 50_000, "{m:?}");
        let j = Judged {
            target: None,
            tol_ppm: 100_000,
            skew_max_nm: None,
        };
        // A matched end settles under the swing: its top and base judged.
        let mut matched = built(&[(0.38e-3, 0.05)]);
        let rm = driven(&mut matched, drive(25.0, 60e-12, 1.0, 0.1));
        let mm = rm.far.as_ref().unwrap().measures();
        assert!(mm.top_ppm < 1_000_000 && mm.base_ppm > 0, "{mm:?}");
        let judged_on = |r: &Ran, limits: Value| -> Vec<Code> {
            let ch: Channel = serde_json::from_value(json!({
                "net": "n", "from": {"pads": ["a/1"]}, "to": {"pads": ["b/1"]},
                "drive": {"impedance": "25 ohm", "rise": "60 ps", "swing": "1 V", "low": "0.1 V"},
                "limits": limits
            }))
            .unwrap();
            assert!(ch.check().is_empty(), "{:?}", ch.check());
            judge("b", "c", &ch, &b, r, j)
                .iter()
                .map(|f| f.code)
                .collect()
        };
        let judged = |limits: Value| judged_on(&r, limits);
        for (key, past, at, code) in [
            (
                "overshoot_max_ppm",
                json!(os - 1),
                json!(os),
                Code::SiOvershoot,
            ),
            (
                "undershoot_max_ppm",
                json!(us - 1),
                json!(us),
                Code::SiUndershoot,
            ),
            (
                "flight_max",
                json!(format!("{} ps", fl - 1.0)),
                json!(format!("{fl} ps")),
                Code::SiFlightTime,
            ),
            (
                "slope_min_v_per_ns",
                json!(format!("{:.3}", sl + 0.001)),
                json!(format!("{sl:.3}")),
                Code::SiSlope,
            ),
        ] {
            assert_eq!(judged(json!({key: past})), [code], "{key} past its measure");
            assert_eq!(judged(json!({key: at})), [], "{key} at its measure");
        }
        for (key, past, at, code) in [
            ("top_min_ppm", mm.top_ppm + 1, mm.top_ppm, Code::SiSignalTop),
            (
                "base_max_ppm",
                mm.base_ppm - 1,
                mm.base_ppm,
                Code::SiSignalBase,
            ),
        ] {
            assert_eq!(
                judged_on(&rm, json!({key: past})),
                [code],
                "{key} past its measure"
            );
            assert_eq!(judged_on(&rm, json!({key: at})), [], "{key} at its measure");
        }
        // A far end that never moves can't be held to flight or slope:
        // findings, never a skip.
        let mut dead = r.clone();
        let f = dead.far.as_mut().unwrap();
        f.edge = None;
        let ch: Channel = serde_json::from_value(json!({
            "net": "n", "from": {"pads": ["a/1"]}, "to": {"pads": ["b/1"]},
            "drive": {"impedance": "25 ohm", "rise": "60 ps", "swing": "1 V"},
            "limits": {"flight_max": "1 ns", "slope_min_v_per_ns": "1", "overshoot_max_ppm": 0}
        }))
        .unwrap();
        let f = judge("b", "c", &ch, &b, &dead, j);
        let got: Vec<(Code, &Value)> = f.iter().map(|x| (x.code, &x.details["reason"])).collect();
        assert_eq!(
            got,
            [
                (Code::SiFlightTime, &json!("no_edge")),
                (Code::SiSlope, &json!("no_edge"))
            ]
        );
        assert!(f[0].message.contains("(either edge)"), "{}", f[0].message);
    }

    #[test]
    fn an_undriven_channels_answer_is_unchanged() {
        let b = built(&[(0.38e-3, 0.05)]);
        let r = run(&b);
        assert!(r.far.is_none());
        let a = answer(&b, &r, Some(50.0), 100_000);
        assert!(a.get("far").is_none(), "{a}");
        // A drive changes nothing of the rest but `from`'s termination.
        let mut d = b.clone();
        let rd = driven(&mut d, drive(50.0, 100e-12, 1.0, 0.0));
        let mut ad = answer(&d, &rd, Some(50.0), 100_000);
        ad.as_object_mut().unwrap().remove("far");
        assert_eq!(ad, a);
    }

    #[test]
    fn a_neck_is_found_where_it_is() {
        let b = built(&[(0.38e-3, 0.02), (0.1e-3, 0.01), (0.38e-3, 0.02)]);
        let r = run(&b);
        let s = stretches(&r, &b.along, 50.0, 0.1);
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].segment, "track/t1");
        assert!((s[0].at_nm - 20_000_000).abs() < 1_500_000, "{s:?}");
        // The rise widens a stretch by up to its own length each way.
        assert!(
            s[0].length_nm >= 10_000_000 && s[0].length_nm < 13_500_000,
            "{s:?}"
        );
        assert!(s[0].ohms > 80.0);
        // The clean line finds nothing.
        let clean = built(&[(0.38e-3, 0.05)]);
        assert!(stretches(&run(&clean), &clean.along, 50.0, 0.1).is_empty());
    }

    #[test]
    fn findings_judge_limits_stubs_and_ranges() {
        let mut b = built(&[(0.38e-3, 0.05)]);
        b.stubs.push(super::super::build::Stub {
            segment: "via/v1".into(),
            len_nm: 1_300_000.0,
            resonance_hz: 15e9,
        });
        b.out_of_range.push(super::super::build::OutOfRange {
            segment: "track/t0".into(),
            model: "microstrip".into(),
            range: "r".into(),
        });
        let r = run(&b);
        let ch: Channel = serde_json::from_value(json!({
            "net": "n", "from": {"pads": ["a/1"]}, "to": {"pads": ["b/1"]},
            "limits": {"return_loss": [{"to": "5 GHz", "db": "60"}],
                       "insertion_loss": [{"to": "20 GHz", "db": "1"}]}
        }))
        .unwrap();
        let f = judge(
            "b",
            "c",
            &ch,
            &b,
            &r,
            Judged {
                target: Some(50.0),
                tol_ppm: 100_000,
                skew_max_nm: None,
            },
        );
        let codes: Vec<Code> = f.iter().map(|x| x.code).collect();
        assert_eq!(
            codes,
            [Code::SiReturnLoss, Code::SiStub, Code::SiOutOfRange],
            "{f:#?}"
        );
        assert_eq!(f[1].refs, ["b:channel/c", "b:via/v1"]);
        assert_eq!(f[2].severity, Severity::Warning);
        let a = answer(&b, &r, Some(50.0), 100_000);
        assert_eq!(a["tdr"]["stretches"], json!([]));
        assert!(a["tdt"]["delay_ps"].as_f64().unwrap() > 250.0);
        let names: Vec<String> = files("c", &r)
            .unwrap()
            .iter()
            .map(|x| x["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            ["c.s2p", "c.tdr.csv", "c.s.csv", "c.tdr.svg", "c.s.svg"]
        );
    }

    #[test]
    fn a_skew_that_cant_be_measured_is_a_finding_and_a_null() {
        let b = built(&[(0.38e-3, 0.05)]);
        let mut r = run(&b);
        r.delays = vec![Some(3e-10), None];
        let ch: Channel = serde_json::from_value(json!({
            "pair": "p", "from": {"pads": ["a/1", "a/2"]}, "to": {"pads": ["b/1", "b/2"]}
        }))
        .unwrap();
        let j = Judged {
            target: None,
            tol_ppm: 100_000,
            skew_max_nm: Some(127_000),
        };
        let f = judge("b", "c", &ch, &b, &r, j);
        assert_eq!(
            (f[0].code, &f[0].details["reason"]),
            (Code::SiSkew, &json!("no_delay"))
        );
        let a = answer(&b, &r, None, 100_000);
        assert_eq!(a["tdt"]["halves_ps"], json!([300.0, null]));
        assert!(a["tdt"].get("skew_ps").is_none());
        assert!(a["notes"].to_string().contains("delay is null"), "{a}");
    }
}
