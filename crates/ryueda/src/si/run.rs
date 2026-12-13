//! A channel run (ryueda 12.D): its network on its band, closed by its
//! terminations (each port's reference renormalized to its end's
//! impedance), seen in mixed mode for a pair; its TDR (impedance along
//! the path, one way) and TDT (the delay through, each half's for a pair);
//! and the findings judged from them. Values are rounded once: ohms to the
//! milliohm, decibels to the hundredth, times to the picosecond, lengths
//! to the nanometre.

use super::build::{Along, Built};
use super::channel::{Channel, db, quantity};
use crate::board::drc::{Finding, finding};
use crate::error::{Code, Error, Result};
use crate::fault::Severity;
use ryu_doc::units::Dim;
use ryu_si::Network;
use ryu_si::time::{Step, delay, rise_time, tdr, tdt};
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

/// The run of a network closed by `built`'s terminations.
pub fn ran(built: &Built, net: &Network, to_hz: f64, points: usize) -> Result<Ran> {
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
    Ok(Ran {
        network: closed,
        mixed,
        profile,
        rise_s: rise_time(to_hz, points).map_err(|e| si_error(e, None))?,
        delays,
        to_hz,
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
    out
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
    json!({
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
    })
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
        ran(b, &network(b, &f).unwrap(), 20e9, 2001).unwrap()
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
