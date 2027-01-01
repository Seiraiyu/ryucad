//! `board si channel add | edit | delete | list | show`, `board si run`
//! and `board si touchstone check` (design 1144, ryueda 12.D). A channel
//! write is judged before it is written: a file whose own checks fail,
//! or that names a net the design lacks, is refused with its first
//! fault.

use super::build::{Ctx, NotBuilt, build};
use super::channel::{self, CHANNELS, Channel, End, KIND};
use crate::board::drc::{Finding, finding, unique};
use crate::board::file::route_path;
use crate::board::route::{answer, start};
use crate::error::{Code, Error, Result};
use crate::fault::Severity;
use crate::id::Id;
use crate::project::Project;
use crate::session::Session;
use crate::write::{Writes, commit, new_id};
use serde_json::{Value, json};

fn invalid(msg: impl Into<String>, param: &str) -> Error {
    Error::new(Code::InvalidParam, msg.into()).with("param", param)
}

fn reference(board: &Id, cid: &Id) -> String {
    format!("{board}:channel/{cid}")
}

/// A channel's summary: its file, kind, nets and faults.
fn summary(board: &Id, cid: &Id, l: &crate::library::Loaded<Channel>) -> Value {
    let mut v = json!({"id": cid, "reference": reference(board, cid),
                       "path": route_path(board, CHANNELS, cid)});
    match &l.item {
        Ok(c) => {
            v["kind"] = json!(if c.is_pair() { "pair" } else { "net" });
            v["net"] = json!(c.net_name());
            v["from"] = json!(c.from.pads);
            v["to"] = json!(c.to.pads);
            v["faults"] = json!(l.faults.iter().map(|f| &f.error).collect::<Vec<_>>());
        }
        Err(e) => v["error"] = json!(e),
    }
    v
}

/// `board.si.channel.list`: a board's channels.
pub fn list(p: &Project, board: &str) -> Result<Value> {
    let b = crate::board::cmd::find(p, board)?;
    let channels: Vec<Value> = b
        .channels
        .iter()
        .map(|(cid, l)| summary(&b.id, cid, l))
        .collect();
    Ok(json!({"board": format!("board/{}", b.id), "channels": channels, "revision": b.revision}))
}

fn find<'a>(p: &'a Project, board: &str, cid: &str) -> Result<(Id, Id, &'a Channel)> {
    let b = crate::board::cmd::find(p, board)?;
    let id = Id::parse(cid, "channel")?;
    let l = b.channels.get(&id).ok_or_else(|| {
        Error::new(
            Code::NotFound,
            format!(
                "board {} has no channel {cid}; `ryueda board si channel list` lists them",
                b.id
            ),
        )
        .with("channel", cid)
    })?;
    let c = l.item.as_ref().map_err(Clone::clone)?;
    Ok((b.id.clone(), id, c))
}

/// `board.si.channel.show`: a channel's document and faults.
pub fn show(p: &Project, board: &str, cid: &str) -> Result<Value> {
    let (bid, id, c) = find(p, board, cid)?;
    let l = &p.boards[&bid].channels[&id];
    let mut v = summary(&bid, &id, l);
    v["channel"] = crate::board::file::value(c, KIND);
    Ok(v)
}

/// What `board.si.channel.add` and `edit` take: each field set when
/// given.
#[derive(Clone, Debug, Default)]
pub struct Fields {
    pub net: Option<String>,
    pub pair: Option<String>,
    pub from: Option<Vec<String>>,
    pub to: Option<Vec<String>>,
    pub from_model: Option<bool>,
    pub to_model: Option<bool>,
    /// An impedance, or `none` to take the default off.
    pub from_termination: Option<String>,
    pub to_termination: Option<String>,
    /// `{to, points}`, or `none` to take it off.
    pub band: Option<Value>,
    /// The whole `limits` object, or `none` to take them off.
    pub limits: Option<Value>,
    /// The whole `drive` object, or `none` to take it off (ryueda 16.G).
    pub drive: Option<Value>,
}

impl Fields {
    fn apply(&self, c: &mut Channel) -> Result<()> {
        if let Some(n) = &self.net {
            c.net = Some(n.clone());
            c.pair = None;
        }
        if let Some(n) = &self.pair {
            c.pair = Some(n.clone());
            c.net = None;
        }
        let end =
            |e: &mut End, pads: &Option<Vec<String>>, model: Option<bool>, t: &Option<String>| {
                if let Some(p) = pads {
                    e.pads = p.clone();
                }
                if let Some(m) = model {
                    e.model = m;
                }
                match t.as_deref() {
                    Some("none") => e.termination = None,
                    Some(t) => e.termination = Some(t.to_owned()),
                    None => {}
                }
            };
        end(
            &mut c.from,
            &self.from,
            self.from_model,
            &self.from_termination,
        );
        end(&mut c.to, &self.to, self.to_model, &self.to_termination);
        if let Some(b) = &self.band {
            c.band = if b.is_null() || b == "none" {
                None
            } else {
                Some(serde_json::from_value(b.clone()).map_err(|e| {
                    invalid(
                        format!("--band is {{\"to\": \"5 GHz\", \"points\": 2001}}: {e}"),
                        "band",
                    )
                })?)
            };
        }
        if let Some(l) = &self.limits {
            c.limits = if l.is_null() || l == "none" {
                channel::Limits::default()
            } else {
                serde_json::from_value(l.clone()).map_err(|e| {
                    invalid(
                        format!("--limits is {{\"impedance_tolerance_ppm\", \"return_loss\": [{{\"to\", \"db\"}}], \"insertion_loss\": [..]}}: {e}"),
                        "limits",
                    )
                })?
            };
        }
        if let Some(d) = &self.drive {
            c.drive = if d.is_null() || d == "none" {
                None
            } else {
                Some(serde_json::from_value(d.clone()).map_err(|e| {
                    invalid(
                        format!("--drive is {{\"impedance\": \"25 ohm\", \"rise\": \"500 ps\", \"swing\": \"3.3 V\", \"low\": \"0 V\"}}: {e}"),
                        "drive",
                    )
                })?)
            };
        }
        Ok(())
    }
}

/// `--limits` as asked (ryueda 15.C): each list kept as given, so the
/// JSON `Fields::apply` reads is what it read before.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LimitsAsk {
    /// How far off its target the TDR may be, millionths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impedance_tolerance_ppm: Option<i64>,
    /// At least this many decibels up to each frequency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_loss: Option<Vec<channel::LossLimit>>,
    /// At most this many decibels up to each frequency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insertion_loss: Option<Vec<channel::LossLimit>>,
    /// The far end's overshoot at most, millionths of its settled step
    /// (needs a drive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overshoot_max_ppm: Option<i64>,
    /// Its ring back under the top after the peak at most, millionths of
    /// its settled step (needs a drive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undershoot_max_ppm: Option<i64>,
    /// Its settled top at least, millionths of the swing (needs a drive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_min_ppm: Option<i64>,
    /// Its settled base at most, millionths of the swing (needs a drive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_max_ppm: Option<i64>,
    /// Its 50 % crossing at most this after the driver's (`1.2 ns`; needs
    /// a drive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flight_max: Option<String>,
    /// Its 10 to 90 % slope at least, volts a nanosecond (`1.5`; needs a
    /// drive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_min_v_per_ns: Option<String>,
}

/// Refuses `c` with its first fault, or a net the design lacks.
fn judged(p: &Project, bid: &Id, cid: &Id, c: &Channel) -> Result<()> {
    let path = route_path(bid, CHANNELS, cid);
    if let Some(f) = c.check().into_iter().find(crate::fault::Fault::is_error) {
        return Err(f.error.with("path", &path));
    }
    let file = crate::board::cmd::board_of(&p.boards[bid])?;
    let nets = crate::board::route::nets(p, &file.design)?;
    crate::board::route::net_of(&nets, &file.design, c.net_name())?;
    Ok(())
}

/// `board.si.channel.add`: one channel, or with `all_controlled` one per
/// controlled net and pair that has none yet, each between the two pads
/// its routed length runs between (8.C's longest pad-to-pad path; a
/// pair's `n` ends at the `n` half's pads on the same parts, else the
/// nearest).
pub fn add(
    session: &mut Session,
    board: &str,
    id: Option<&str>,
    f: &Fields,
    all_controlled: bool,
    expected: Option<&str>,
) -> Result<Value> {
    let (bid, before) = start(session, board, expected)?;
    let mut made = Vec::new();
    let mut skipped = Vec::new();
    let mut w = Writes::default();
    if all_controlled {
        for (cid, c, why) in controlled(session, &bid)? {
            match why {
                Some(why) => skipped.push(json!({"net": c.net_name(), "reason": why})),
                None => {
                    w.put(route_path(&bid, CHANNELS, &cid), &c, KIND);
                    made.push(json!({"id": cid, "reference": reference(&bid, &cid),
                                     "channel": crate::board::file::value(&c, KIND)}));
                }
            }
        }
    } else {
        let p = session.project();
        let mut c = Channel {
            net: None,
            pair: None,
            from: End {
                pads: Vec::new(),
                model: false,
                termination: None,
            },
            to: End {
                pads: Vec::new(),
                model: false,
                termination: None,
            },
            drive: None,
            limits: Default::default(),
            band: None,
        };
        f.apply(&mut c)?;
        let taken = &p.boards[&bid].channels;
        let cid = new_id(id, "channel", |s| taken.keys().any(|k| k.as_str() == s))?;
        judged(p, &bid, &cid, &c)?;
        w.put(route_path(&bid, CHANNELS, &cid), &c, KIND);
        made.push(json!({"id": cid, "reference": reference(&bid, &cid),
                         "channel": crate::board::file::value(&c, KIND)}));
    }
    if !made.is_empty() {
        commit(session, &format!("board {bid} channel"), w)?;
    }
    let mut v = json!({"channels": made});
    if all_controlled {
        v["skipped"] = json!(skipped);
    }
    Ok(answer(session, &bid, v, before))
}

/// Each controlled net and pair without a channel: its channel, or why
/// it has none.
fn controlled(session: &mut Session, bid: &Id) -> Result<Vec<(Id, Channel, Option<String>)>> {
    let check = session.board_check(bid)?;
    let p = session.project();
    let b = &p.boards[bid];
    let file = crate::board::cmd::board_of(b)?;
    let st = crate::board::stackup::on(&p.presets, b, file);
    let has: std::collections::BTreeSet<String> = b
        .channels
        .values()
        .filter_map(|l| l.item.as_ref().ok())
        .map(|c| c.net_name().to_owned())
        .collect();
    let local = |r: &str| r.split_once(':').map_or(r, |x| x.1).to_owned();
    let mut out = Vec::new();
    for net in check.rules.target_of.keys() {
        let pair = check.rules.pair_of.get(net);
        if matches!(pair, Some((_, crate::conn::Polarity::N))) || has.contains(net) {
            continue;
        }
        let cid = Id::parse(&net.replace(['/', ':'], "_"), "channel")?;
        let l = crate::board::length::of_net(&check.shapes, &st, net);
        let ends = l
            .pairs
            .iter()
            .filter_map(|(a, z, d)| d.map(|d| (d, a.clone(), z.clone())))
            .max_by(|x, y| x.0.cmp(&y.0).then(y.1.cmp(&x.1)));
        let blank = |pads: Vec<String>| End {
            pads,
            model: false,
            termination: None,
        };
        let Some((_, a, z)) = ends else {
            let c = Channel {
                net: Some(net.clone()),
                pair: None,
                from: blank(Vec::new()),
                to: blank(Vec::new()),
                drive: None,
                limits: Default::default(),
                band: None,
            };
            out.push((
                cid,
                c,
                Some("its pads aren't routed to each other yet".into()),
            ));
            continue;
        };
        let (a, z) = (local(&a), local(&z));
        let c = match pair {
            None => Channel {
                net: Some(net.clone()),
                pair: None,
                from: blank(vec![a]),
                to: blank(vec![z]),
                drive: None,
                limits: Default::default(),
                band: None,
            },
            Some((q, _)) => {
                // The n half's pad on each end: on the same part when it
                // has one, else the nearest (a pair through two series
                // parts, R5 and R6); ties by reference.
                let on = |pad: &str| -> Option<String> {
                    let part = pad.split_once('/')?.0;
                    let me = check
                        .shapes
                        .pads
                        .iter()
                        .find(|x| local(&x.reference) == pad)?;
                    check
                        .shapes
                        .pads
                        .iter()
                        .filter(|x| x.net.as_deref() == Some(q.as_str()))
                        .map(|x| {
                            let r = local(&x.reference);
                            let other = r.split_once('/').is_none_or(|y| y.0 != part);
                            let (dx, dy) = ((x.at.x - me.at.x) as i128, (x.at.y - me.at.y) as i128);
                            ((other, dx * dx + dy * dy), r)
                        })
                        .min()
                        .map(|x| x.1)
                };
                match (on(&a), on(&z)) {
                    (Some(an), Some(zn)) => Channel {
                        net: None,
                        pair: Some(net.clone()),
                        from: blank(vec![a, an]),
                        to: blank(vec![z, zn]),
                        drive: None,
                        limits: Default::default(),
                        band: None,
                    },
                    _ => {
                        let c = Channel {
                            net: None,
                            pair: Some(net.clone()),
                            from: blank(Vec::new()),
                            to: blank(Vec::new()),
                            drive: None,
                            limits: Default::default(),
                            band: None,
                        };
                        out.push((cid, c, Some(format!("{q} has no pads"))));
                        continue;
                    }
                }
            }
        };
        out.push((cid, c, None));
    }
    Ok(out)
}

/// `board.si.channel.edit`: fields of a channel replaced.
pub fn edit(
    session: &mut Session,
    board: &str,
    cid: &str,
    f: &Fields,
    expected: Option<&str>,
) -> Result<Value> {
    let (bid, before) = start(session, board, expected)?;
    let p = session.project();
    let (_, id, c) = find(p, board, cid)?;
    let mut c = c.clone();
    f.apply(&mut c)?;
    judged(p, &bid, &id, &c)?;
    let mut w = Writes::default();
    w.put(route_path(&bid, CHANNELS, &id), &c, KIND);
    commit(session, &format!("board {bid} channel {id}"), w)?;
    Ok(answer(
        session,
        &bid,
        json!({"channels": [{"id": id, "reference": reference(&bid, &id),
                             "channel": crate::board::file::value(&c, KIND)}]}),
        before,
    ))
}

pub fn delete(
    session: &mut Session,
    board: &str,
    ids: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    crate::board::route::delete(session, board, CHANNELS, "channel", ids, expected)
}

/// What a run of one channel answers, and its findings.
pub struct Ran {
    pub answer: Value,
    pub findings: Vec<Finding>,
    pub files: Vec<Value>,
}

/// One channel run, from the session's caches when its inputs haven't
/// moved.
pub fn run_one(session: &mut Session, bid: &Id, cid: &Id, files: bool) -> Result<Ran> {
    let check = session.board_check(bid)?;
    let disk = super::cache::disk();
    let p = session.project();
    let b = &p.boards[bid];
    let file = crate::board::cmd::board_of(b)?;
    let me = reference(bid, cid);
    let c = b.channels[cid].item.as_ref().map_err(Clone::clone)?.clone();
    if let Some(f) = b.channels[cid].faults.iter().find(|f| f.is_error()) {
        return Err(f.error.clone().with("channel", &me));
    }
    let cx = Ctx {
        p,
        file,
        check: &check,
        board: bid,
        reference: me.clone(),
    };
    let built = match build(&cx, &c) {
        Ok(x) => x,
        Err(NotBuilt::Refused(e)) => return Err(e.with("channel", &me)),
        Err(NotBuilt::Open { net, from, to }) => {
            let f = finding(
                Code::SiOpen,
                Severity::Error,
                bid.as_str(),
                vec![me.clone()],
                format!(
                    "channel {cid}'s net {net} isn't routed from {from} to {to}, so it isn't simulated"
                ),
                json!({"channel": me, "net": net, "from": from, "to": to}),
            );
            return Ok(Ran {
                answer: json!({"channel": cid, "reference": me, "open": true}),
                findings: vec![f],
                files: Vec::new(),
            });
        }
    };
    let rules = &check.rules;
    let net = built.nets[0].clone();
    let target = rules.target_of.get(&net).map(|m| *m as f64 / 1000.0);
    let tol = c
        .limits
        .impedance_tolerance_ppm
        .unwrap_or_else(|| rules.impedance_tolerance(Some(&net)).value);
    let skew = built
        .pair
        .as_ref()
        .and_then(|(pn, _)| rules.pair_on(pn, 0).skew_max.map(|r| r.value));
    let (to_hz, points) = c.band();
    let freqs =
        ryu_si::time::uniform(to_hz, points).map_err(|e| super::run::si_error(e, Some(&me)))?;
    let key = super::cache::key(&built.key_text(), to_hz, points);
    let mut memo = std::mem::take(&mut session.channels);
    let got = super::cache::cached(&mut memo, disk.as_ref(), &key, || {
        super::run::network(&built, &freqs)
    });
    session.channels = memo;
    let (net_s, cached) = got.map_err(|e| e.with("channel", &me))?;
    let drive = c.drive.as_ref().and_then(|d| d.read());
    let r = super::run::ran(&built, &net_s, to_hz, points, drive.as_ref())
        .map_err(|e| e.with("channel", &me))?;
    let findings = super::run::judge(
        bid.as_str(),
        cid.as_str(),
        &c,
        &built,
        &r,
        super::run::Judged {
            target,
            tol_ppm: tol,
            skew_max_nm: skew,
        },
    );
    let mut answer = super::run::answer(&built, &r, target, tol);
    answer["channel"] = json!(cid);
    answer["reference"] = json!(me);
    answer["kind"] = json!(if c.is_pair() { "pair" } else { "net" });
    // Where the network came from isn't part of the answer, which is the
    // same either way (as `sim run`'s).
    let _ = cached;
    Ok(Ran {
        answer,
        findings,
        files: if files {
            super::run::files(cid.as_str(), &r)?
        } else {
            Vec::new()
        },
    })
}

/// `board.si.run`: a board's channels (or one), each's answer, and their
/// findings with the board's waivers applied.
pub fn run(session: &mut Session, board: &str, only: Option<&str>, files: bool) -> Result<Value> {
    let p = session.project();
    let b = crate::board::cmd::find(p, board)?;
    let bid = b.id.clone();
    crate::board::cmd::refuse_unreadable(p, b)?;
    let ids: Vec<Id> = match only {
        Some(c) => vec![find(p, board, c)?.1],
        None => b.channels.keys().cloned().collect(),
    };
    let mut answers = Vec::new();
    let mut findings = Vec::new();
    let mut out_files = Vec::new();
    for cid in &ids {
        let r = run_one(session, &bid, cid, files)?;
        answers.push(r.answer);
        findings.extend(r.findings);
        out_files.extend(r.files);
    }
    let mut findings = unique(findings);
    let waivers = session
        .project()
        .boards
        .get(&bid)
        .and_then(|b| b.rules.as_ref())
        .and_then(|r| r.item.as_ref().ok())
        .map(|r| r.waivers.clone())
        .unwrap_or_default();
    let unused = crate::board::rules::apply_waivers(&mut findings, &waivers, bid.as_str());
    drop(unused);
    let passed = !findings.iter().any(Finding::is_error);
    let mut v = json!({
        "board": format!("board/{bid}"),
        "channels": answers,
        "findings": findings,
        "passed": passed,
    });
    if files {
        v["files"] = json!(out_files);
    }
    Ok(v)
}

/// The findings of every channel of a board, for `board drc --si` and a
/// release's check: a channel that can't run is its refusal as an error.
pub fn findings(session: &mut Session, bid: &Id) -> Result<Vec<Finding>> {
    let ids: Vec<Id> = session.project().boards[bid]
        .channels
        .keys()
        .cloned()
        .collect();
    let mut out = Vec::new();
    for cid in &ids {
        match run_one(session, bid, cid, false) {
            Ok(r) => out.extend(r.findings),
            Err(e) => out.push(finding(
                e.code,
                Severity::Error,
                bid.as_str(),
                vec![reference(bid, cid)],
                e.message.clone(),
                e.details.clone(),
            )),
        }
    }
    Ok(out)
}

/// `board.si.touchstone.check`: a Touchstone file of a library (`usb.s4p`,
/// or `lib/<alias>/touchstone/<name>`): its ports, references, band and
/// points, and what reading, passivity and causality find.
pub fn touchstone_check(p: &Project, file: &str) -> Result<Value> {
    let (alias, name) = match file.strip_prefix("lib/") {
        Some(rest) => match rest.split_once("/touchstone/") {
            Some((a, n)) => (a, n),
            None => {
                return Err(invalid(
                    format!("{file} isn't lib/<alias>/touchstone/<name>"),
                    "file",
                ));
            }
        },
        None => (crate::project::SELF, file),
    };
    let lib = p.library(alias)?;
    let f = lib.touchstone.get(name).ok_or_else(|| {
        Error::new(
            Code::NotFound,
            format!("no Touchstone file {name} in library {alias}'s touchstone/"),
        )
        .with("file", file)
    })?;
    let path = super::binding::path(lib, name);
    let faults = super::binding::file_faults(f, &path);
    let mut v = json!({
        "file": path, "ports": f.ports, "blake3": f.blake3,
        "faults": faults.iter().map(|x| json!({"severity": x.severity, "error": x.error})).collect::<Vec<_>>(),
    });
    if let Ok(r) = &f.read {
        let n = &r.network;
        let pass = ryu_si::checks::passivity(n);
        v["version"] = json!(match r.version {
            ryu_si::touchstone::Version::V1 => "1.1",
            ryu_si::touchstone::Version::V2 => "2.0",
        });
        v["references_ohms"] = json!(n.z0());
        v["points"] = json!(n.freqs().len());
        v["from_hz"] = json!(n.freqs()[0]);
        v["to_hz"] = json!(n.freqs()[n.freqs().len() - 1]);
        v["passivity"] =
            json!({"worst": pass.worst, "freq_hz": pass.freq, "passive": pass.passive()});
        if let Ok(c) = ryu_si::checks::causality(n) {
            v["causality"] = json!({"worst": c.worst, "freq_hz": c.freq,
                                    "entry": format!("S{}{}", c.entry.0 + 1, c.entry.1 + 1),
                                    "causal": c.causal()});
        }
        v["comments"] = json!(r.comments);
    }
    Ok(v)
}

#[cfg(test)]
mod ask_tests {
    use super::*;
    use crate::input::{OrNone, read};

    #[test]
    fn bands_and_limits_round_trip_with_none() {
        for v in [
            json!({"to": "5 GHz", "points": 2001}),
            json!({"to": "100 GHz", "points": 2001}),
            json!("none"),
        ] {
            let b: OrNone<channel::Band> = read(v.clone(), "/band").unwrap();
            assert_eq!(serde_json::to_value(&b).unwrap(), v);
        }
        for v in [
            json!({"impedance_tolerance_ppm": 150000}),
            json!({"insertion_loss": [{"to": "1 GHz", "db": "0.01"}]}),
            json!({"impedance_tolerance_ppm": 100000, "return_loss": [{"to": "480 MHz", "db": "10"}], "insertion_loss": [{"to": "1 GHz", "db": "3"}]}),
            json!({"return_loss": []}),
            json!("none"),
        ] {
            let l: OrNone<LimitsAsk> = read(v.clone(), "/limits").unwrap();
            assert_eq!(serde_json::to_value(&l).unwrap(), v);
        }
        let e = read::<OrNone<channel::Band>>(json!({"to": "5 GHz", "point": 2001}), "/band")
            .unwrap_err();
        assert_eq!(e.details["pointer"], "/band/point", "{e:?}");
        assert_eq!(e.details["known"], json!(["to", "points"]), "{e:?}");
        let e = read::<OrNone<channel::Band>>(json!("off"), "/band").unwrap_err();
        assert_eq!(e.details["pointer"], "/band", "{e:?}");
        assert_eq!(e.details["wanted"], "an object, or \"none\"", "{e:?}");
        let e = read::<OrNone<LimitsAsk>>(
            json!({"return_loss": [{"to": "480 MHz", "db": 10}]}),
            "/limits",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/limits/return_loss/0/db", "{e:?}");
        assert_eq!(e.details["wanted"], "a string", "{e:?}");
    }
}
