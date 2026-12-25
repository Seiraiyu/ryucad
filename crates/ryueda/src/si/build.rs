//! A channel's elements from the routed board (ryueda 12.D): each step
//! of its path ([`super::path`]) as a `ryu_si` element on the stackup's
//! line at that layer, with the stackup's loss; a pair's halves zipped
//! into coupled runs where they run side by side (8.C's coupling: edges
//! within twice the pair's gap) and legs where they don't; each end's
//! part as its Touchstone file when the end says `model`.
//!
//! Stated approximations:
//! - a via's pad is its diameter and its antipad that plus twice the
//!   net's clearance; the εr around it is the stackup's dielectrics'
//!   thickness-weighted mean;
//! - a coupled run's length is 8.C's coupled length along the `p` half,
//!   its gap the narrowest of its runs; what each half's coupled tracks
//!   run beyond it follows as legs;
//! - a pair whose halves couple in a different order of runs runs
//!   uncoupled, and the answer says so;
//! - a track leaving a via the path passes through, on a layer the path
//!   doesn't use, isn't a stub (the via's own unused barrel is).

use super::channel::{Channel, End};
use super::path::{NoPath, Step, StubFrom, route};
use crate::board::drc::BoardCheck;
use crate::board::file::Board;
use crate::board::stackup::{self, StackLayer, Stackup};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::project::{Project, SELF};
use ryu_board::impedance::{C0, Geometry, Loss};
use ryu_si::channel::Element;
use ryu_si::via::Via;
use std::collections::BTreeMap;

const NM: f64 = 1e-9;

/// A stretch of the channel as the TDR maps it: one way, along the
/// path (the `p` half's for a pair).
#[derive(Clone, Debug, PartialEq)]
pub struct Along {
    pub segment: String,
    pub start_nm: f64,
    pub len_nm: f64,
    pub start_s: f64,
    pub delay_s: f64,
}

/// A stub: a branch or a via's unused barrel.
#[derive(Clone, Debug, PartialEq)]
pub struct Stub {
    pub segment: String,
    pub len_nm: f64,
    pub resonance_hz: f64,
}

/// A segment outside its model's stated range.
#[derive(Clone, Debug, PartialEq)]
pub struct OutOfRange {
    pub segment: String,
    pub model: String,
    pub range: String,
}

#[derive(Clone, Debug)]
pub struct Built {
    pub elements: Vec<Element>,
    pub along: Vec<Along>,
    pub stubs: Vec<Stub>,
    pub out_of_range: Vec<OutOfRange>,
    /// The pair's halves (`p`, `n`), for a pair.
    pub pair: Option<(String, String)>,
    /// The nets it runs on.
    pub nets: Vec<String>,
    /// Each end's termination per conductor, ohms; `from`'s the drive's
    /// impedance when the channel has one.
    pub z_from: f64,
    pub z_to: f64,
    /// The effective εr of the path's first line: TDT skew in length.
    pub eeff: f64,
    /// Touchstone files the ends read: project path and BLAKE3.
    pub files: Vec<(String, String)>,
    /// What the answer says of how it was built.
    pub notes: Vec<String>,
}

impl Built {
    /// Every number the network depends on, as text: the cache's key.
    pub fn key_text(&self) -> String {
        format!(
            "{:?}|{:?}|{}|{}|{:?}",
            self.elements, self.files, self.z_from, self.z_to, self.pair
        )
    }
}

fn invalid(reason: String, channel: &str) -> Error {
    Error::new(
        Code::SiNetworkInvalid,
        format!("channel {channel}: {reason}"),
    )
    .with("channel", channel)
    .with("reason", reason)
}

/// Why a channel isn't built: refused, or open (a finding, `si_open`).
pub enum NotBuilt {
    Refused(Error),
    Open {
        net: String,
        from: String,
        to: String,
    },
}

impl From<Error> for NotBuilt {
    fn from(e: Error) -> NotBuilt {
        NotBuilt::Refused(e)
    }
}

/// The context a channel is built in.
pub struct Ctx<'a> {
    pub p: &'a Project,
    pub file: &'a Board,
    pub check: &'a BoardCheck,
    pub board: &'a Id,
    /// `<board>:channel/<id>`.
    pub reference: String,
}

pub fn build(cx: &Ctx, ch: &Channel) -> std::result::Result<Built, NotBuilt> {
    let st = stackup::of(&cx.p.presets, cx.file);
    let nets = crate::board::route::nets(cx.p, &cx.file.design)?;
    let net = crate::board::route::net_of(&nets, &cx.file.design, ch.net_name())?;
    let pair = if ch.is_pair() {
        match cx.check.rules.pair_of.get(&net) {
            Some((q, crate::conn::Polarity::P)) => Some((net.clone(), q.clone())),
            _ => {
                return Err(invalid(
                    format!("{net} isn't a pair's p half in the design"),
                    &cx.reference,
                )
                .into());
            }
        }
    } else {
        None
    };
    let full = |pad: &str| format!("{}:{pad}", cx.board);
    let path = |net: &str, k: usize| -> std::result::Result<Vec<Step>, NotBuilt> {
        let (a, b) = (full(&ch.from.pads[k]), full(&ch.to.pads[k]));
        route(&cx.check.shapes, &st, net, &a, &b).map_err(|e| match e {
            NoPath::Open => NotBuilt::Open {
                net: net.to_owned(),
                from: ch.from.pads[k].clone(),
                to: ch.to.pads[k].clone(),
            },
            NoPath::Pad(r) => NotBuilt::Refused(invalid(
                format!(
                    "pad {} isn't on net {net}",
                    r.split_once(':').map_or(&*r, |x| x.1)
                ),
                &cx.reference,
            )),
        })
    };
    let lines = Lines::new(cx, &st)?;
    let mut b = Built {
        elements: Vec::new(),
        along: Vec::new(),
        stubs: Vec::new(),
        out_of_range: Vec::new(),
        pair: pair.clone(),
        nets: match &pair {
            Some((p, q)) => vec![p.clone(), q.clone()],
            None => vec![net.clone()],
        },
        // A drive's impedance closes `from` (ryueda 16.G).
        z_from: match ch.drive.as_ref().and_then(|d| d.read()) {
            Some(d) => d.impedance,
            None => Channel::termination(&ch.from),
        },
        z_to: Channel::termination(&ch.to),
        eeff: 1.0,
        files: Vec::new(),
        notes: Vec::new(),
    };
    let mut occs = None;
    if ch.from.model {
        let (e, a) = end_block(cx, &mut occs, &ch.from, true, &mut b)?;
        b.elements.push(e);
        b.along.push(a);
    }
    match &pair {
        None => {
            let steps = path(&net, 0)?;
            for s in &steps {
                for (e, a) in lines.element(cx, s, &net, &mut b)? {
                    b.elements.push(e);
                    if let Some(a) = a {
                        b.along.push(a);
                    }
                }
            }
        }
        Some((pn, qn)) => {
            let ps = path(pn, 0)?;
            let qs = path(qn, 1)?;
            pair_elements(cx, &lines, pn, qn, &ps, &qs, &mut b)?;
        }
    }
    if ch.to.model {
        let (e, a) = end_block(cx, &mut occs, &ch.to, false, &mut b)?;
        b.elements.push(e);
        b.along.push(a);
    }
    // Positions along the path, in order.
    let (mut nm, mut t) = (0.0, 0.0);
    for a in &mut b.along {
        a.start_nm = nm;
        a.start_s = t;
        nm += a.len_nm;
        t += a.delay_s;
    }
    if b.elements.is_empty() {
        return Err(invalid("its path has no copper".into(), &cx.reference).into());
    }
    Ok(b)
}

/// The stackup's lines and losses, layer by layer.
struct Lines {
    geo: Vec<Option<Geometry>>,
    /// An outer layer's line against the plane past its reference: what a
    /// track over a void in its reference runs against.
    far: Vec<Option<Geometry>>,
    loss: Vec<Loss>,
    er_mean: f64,
    clearance: BTreeMap<String, i64>,
    reference: String,
}

impl Lines {
    fn new(cx: &Ctx, st: &Stackup) -> Result<Lines> {
        let n = st.copper();
        let mask = cx.check.preset.solder_mask;
        let geo = (0..n).map(|l| stackup::line(st, l, mask).ok()).collect();
        let loss = (0..n).map(|l| stackup::loss(st, l)).collect();
        let (mut sum, mut h) = (0.0, 0.0);
        for l in &st.layers {
            if let StackLayer::Dielectric {
                thickness_nm,
                er_ppm: Some(er),
                ..
            } = l
            {
                sum += *thickness_nm as f64 * *er as f64 / 1e6;
                h += *thickness_nm as f64;
            }
        }
        Ok(Lines {
            far: (0..n).map(|l| far_line(st, l, n, mask)).collect(),
            geo,
            loss,
            er_mean: if h > 0.0 { sum / h } else { 1.0 },
            clearance: cx
                .check
                .rules
                .class_of
                .keys()
                .map(|n| (n.clone(), cx.check.rules.clearance(Some(n)).value))
                .collect(),
            reference: cx.reference.clone(),
        })
    }

    /// The share of a track over no copper of its reference (an outer
    /// layer's; an inner layer's voids aren't modelled).
    fn void_share(&self, cx: &Ctx, id: &Id, layer: usize) -> f64 {
        let n = cx.check.shapes.n();
        let r = if layer == 0 {
            1
        } else if layer + 1 == n {
            n - 2
        } else {
            return 0.0;
        };
        cx.check
            .shapes
            .tracks
            .iter()
            .find(|t| t.id == *id)
            .map_or(0.0, |t| {
                crate::board::controlled::void_share(
                    &cx.check.shapes,
                    &cx.check.conn.built.layout,
                    &cx.check.rules,
                    t,
                    r,
                )
            })
    }

    fn geometry(&self, layer: usize) -> Result<Geometry> {
        self.geo.get(layer).copied().flatten().ok_or_else(|| {
            invalid(
                format!("the stackup gives layer {layer} no line (a dielectric with no er_ppm)"),
                &self.reference,
            )
        })
    }

    fn via(&self, cx: &Ctx, id: &Id, net: &str, len: f64, stub: f64) -> Result<(Via, String)> {
        let v = cx
            .check
            .shapes
            .vias
            .iter()
            .find(|v| v.id == *id)
            .ok_or_else(|| invalid(format!("no via {id}"), &self.reference))?;
        let clearance = self
            .clearance
            .get(net)
            .copied()
            .unwrap_or_else(|| cx.check.rules.clearance(None).value);
        let via = Via {
            drill: v.drill_nm as f64 * NM,
            pad: v.diameter_nm as f64 * NM,
            antipad: (v.diameter_nm + 2 * clearance) as f64 * NM,
            length: len * NM,
            stub: stub * NM,
            er: self.er_mean,
        };
        Ok((via, format!("via/{id}")))
    }

    /// A single-ended step's element and where it lies along the path
    /// (none for a stub, which hangs off it).
    fn element(
        &self,
        cx: &Ctx,
        s: &Step,
        net: &str,
        b: &mut Built,
    ) -> Result<Vec<(Element, Option<Along>)>> {
        let seg = s.segment();
        let line_of = |layer: usize, w: i64| -> Result<(Geometry, f64)> {
            let g = self.geometry(layer)?;
            Ok((g, w as f64))
        };
        match s {
            Step::Track {
                id,
                layer,
                width_nm,
                len,
            } => {
                let (g, w) = line_of(*layer, *width_nm)?;
                self.range(&g, w, &seg, b);
                let geometry = g.scaled(NM);
                if b.along.is_empty() || b.eeff == 1.0 {
                    b.eeff = geometry.line(w * NM).eeff;
                }
                let line = |geometry: Geometry, len: f64| {
                    let delay = ryu_si::line::delay(&geometry, w * NM, len * NM);
                    (
                        Element::Line {
                            geometry,
                            w: w * NM,
                            len: len * NM,
                            loss: self.loss[*layer],
                        },
                        Some(Along {
                            segment: seg.clone(),
                            start_nm: 0.0,
                            len_nm: len,
                            start_s: 0.0,
                            delay_s: delay,
                        }),
                    )
                };
                // A share over a void runs against the next plane out, in
                // the middle of the step.
                let share = self.void_share(cx, id, *layer);
                match self.far.get(*layer).copied().flatten() {
                    Some(far) if share > 0.0 => {
                        let v = len * share;
                        let c = (len - v) / 2.0;
                        b.notes.push(format!(
                            "{seg}: {:.0} % of it lies over no reference copper, run against the next plane out",
                            share * 100.0
                        ));
                        Ok(vec![
                            line(geometry, c),
                            line(far.scaled(NM), v),
                            line(geometry, c),
                        ])
                    }
                    _ => Ok(vec![line(geometry, *len)]),
                }
            }
            Step::Stub {
                from: StubFrom::Track {
                    layer, width_nm, ..
                },
                len,
            } => {
                let (g, w) = line_of(*layer, *width_nm)?;
                self.range(&g, w, &seg, b);
                let geometry = g.scaled(NM);
                let delay = ryu_si::line::delay(&geometry, w * NM, len * NM);
                b.stubs.push(Stub {
                    segment: seg,
                    len_nm: *len,
                    resonance_hz: 1.0 / (4.0 * delay),
                });
                Ok(vec![(
                    Element::Stub {
                        geometry,
                        w: w * NM,
                        len: len * NM,
                        loss: self.loss[*layer],
                    },
                    None,
                )])
            }
            Step::Via { id, len, stub, .. } => {
                Ok(vec![self.via_element(cx, id, net, *len, *stub, b)?])
            }
            Step::Stub {
                from: StubFrom::Via { id },
                len,
            } => Ok(vec![self.via_element(cx, id, net, 0.0, *len, b)?]),
        }
    }

    /// A via used over `len` of its barrel, with `stub` beyond (both nm);
    /// a via the path only touches has no barrel used.
    fn via_element(
        &self,
        cx: &Ctx,
        id: &Id,
        net: &str,
        len: f64,
        stub: f64,
        b: &mut Built,
    ) -> Result<(Element, Option<Along>)> {
        let (via, seg) = self.via(cx, id, net, len, stub)?;
        if !via.in_range() {
            b.out_of_range.push(OutOfRange {
                segment: seg.clone(),
                model: "via".into(),
                range: VIA_RANGE.into(),
            });
        }
        if let Some(f) = via.stub_resonance() {
            b.stubs.push(Stub {
                segment: seg.clone(),
                len_nm: stub,
                resonance_hz: f,
            });
        }
        let along = (len > 0.0).then(|| Along {
            segment: seg,
            start_nm: 0.0,
            len_nm: len,
            start_s: 0.0,
            delay_s: via.delay(),
        });
        Ok((Element::Via(via), along))
    }

    fn range(&self, g: &Geometry, w: f64, seg: &str, b: &mut Built) {
        if !g.in_range(w, None) {
            let model = g.single(w).0;
            b.out_of_range.push(OutOfRange {
                segment: seg.to_owned(),
                model: model.name().into(),
                range: model.range().into(),
            });
        }
    }
}

/// An outer layer's microstrip against the copper past its reference:
/// the two dielectrics and the reference's copper between as one
/// dielectric, its εr their thickness-weighted mean (stated); `None` on a
/// board of two layers or a dielectric with no εr.
fn far_line(
    st: &Stackup,
    l: usize,
    n: usize,
    mask: Option<crate::board::preset::SolderMask>,
) -> Option<Geometry> {
    if n < 3 || (l != 0 && l + 1 != n) {
        return None;
    }
    let layers: Vec<&StackLayer> = if l == 0 {
        st.layers.iter().collect()
    } else {
        st.layers.iter().rev().collect()
    };
    let t = match layers.first()? {
        StackLayer::Copper { thickness_nm, .. } => *thickness_nm as f64,
        _ => return None,
    };
    let (mut h, mut er_h, mut d) = (0.0, 0.0, 0.0);
    for x in &layers[1..4.min(layers.len())] {
        match x {
            StackLayer::Copper { thickness_nm, .. } => h += *thickness_nm as f64,
            StackLayer::Dielectric {
                thickness_nm,
                er_ppm,
                ..
            } => {
                let th = *thickness_nm as f64;
                h += th;
                d += th;
                er_h += th * (*er_ppm)? as f64 / 1e6;
            }
        }
    }
    let er = er_h / d;
    Some(match mask {
        Some(m) => Geometry::CoatedMicrostrip {
            h,
            t,
            er,
            mask: ryu_board::impedance::Mask {
                c: m.thickness_nm as f64,
                er: m.er_ppm as f64 / 1e6,
            },
        },
        None => Geometry::Microstrip { h, t, er },
    })
}

/// [`Via::in_range`]'s ranges, as text.
pub const VIA_RANGE: &str =
    "0.1 mm <= drill <= 1 mm, drill < pad < antipad <= 10 drill, 0.5 drill <= barrel <= 30 drill";

fn pair_elements(
    cx: &Ctx,
    lines: &Lines,
    pn: &str,
    qn: &str,
    ps: &[Step],
    qs: &[Step],
    b: &mut Built,
) -> Result<()> {
    let s = &cx.check.shapes;
    let n = s.n();
    // 8.C's coupled runs, layer by layer.
    let mut coupled: BTreeMap<Id, (f64, i64)> = BTreeMap::new();
    let mut partner: std::collections::BTreeSet<Id> = Default::default();
    for l in 0..n {
        let on = |net: &str| -> Vec<&crate::board::shapes::TrackInfo> {
            s.tracks
                .iter()
                .filter(|t| t.net == net && t.layer.index(n) == Some(l))
                .collect()
        };
        let (a, q) = (on(pn), on(qn));
        if a.is_empty() || q.is_empty() {
            continue;
        }
        let gap = cx.check.rules.pair_on(pn, l).gap.value;
        for r in crate::board::pairs::coupled(&a, &q, gap, n) {
            let e = coupled.entry(r.a.clone()).or_insert((0.0, i64::MAX));
            e.0 += r.length_nm as f64;
            e.1 = e.1.min(r.gap_nm);
            partner.insert(r.b.clone());
        }
    }
    let class = |st: &Step, mine: &dyn Fn(&Id) -> bool| match st {
        Step::Track { id, .. } => mine(id),
        _ => false,
    };
    let groups = |steps: &[Step], mine: &dyn Fn(&Id) -> bool| -> Vec<(bool, Vec<usize>)> {
        let mut g: Vec<(bool, Vec<usize>)> = Vec::new();
        for (k, st) in steps.iter().enumerate() {
            // A stub joins whatever group it hangs in.
            let c = match st {
                Step::Stub { .. } => g.last().map(|x| x.0).unwrap_or(false),
                _ => class(st, mine),
            };
            match g.last_mut() {
                Some((x, v)) if *x == c => v.push(k),
                _ => g.push((c, vec![k])),
            }
        }
        g
    };
    let gp = groups(ps, &|id| coupled.contains_key(id));
    let gq = groups(qs, &|id| partner.contains(id));
    let same = gp.len() == gq.len() && gp.iter().zip(&gq).all(|(x, y)| x.0 == y.0);
    let chain = |steps: &[Step],
                 idx: &[usize],
                 net: &str,
                 b: &mut Built,
                 along: bool|
     -> Result<Vec<Element>> {
        let mut out = Vec::new();
        for &k in idx {
            for (e, a) in lines.element(cx, &steps[k], net, b)? {
                out.push(e);
                if along && let Some(a) = a {
                    b.along.push(a);
                }
            }
        }
        Ok(out)
    };
    if !same {
        b.notes.push(format!(
            "pair {pn}/{qn}'s halves couple in a different order of runs, so the channel runs them uncoupled"
        ));
        let all_p: Vec<usize> = (0..ps.len()).collect();
        let all_q: Vec<usize> = (0..qs.len()).collect();
        let p = chain(ps, &all_p, pn, b, true)?;
        let q = chain(qs, &all_q, qn, b, false)?;
        b.elements.push(Element::Legs(p, q));
        return Ok(());
    }
    for ((c, ip), (_, iq)) in gp.iter().zip(&gq) {
        if !c {
            let p = chain(ps, ip, pn, b, true)?;
            let q = chain(qs, iq, qn, b, false)?;
            b.elements.push(Element::Legs(p, q));
            continue;
        }
        // A coupled group: its runs, then what each half runs beyond.
        let tracks = |steps: &[Step], idx: &[usize]| -> Vec<(Id, usize, i64, f64)> {
            idx.iter()
                .filter_map(|k| match &steps[*k] {
                    Step::Track {
                        id,
                        layer,
                        width_nm,
                        len,
                    } => Some((id.clone(), *layer, *width_nm, *len)),
                    _ => None,
                })
                .collect()
        };
        let (tp, tq) = (tracks(ps, ip), tracks(qs, iq));
        let lc: f64 = tp
            .iter()
            .map(|t| coupled.get(&t.0).map_or(0.0, |x| x.0.min(t.3)))
            .sum();
        let gap = tp
            .iter()
            .filter_map(|t| coupled.get(&t.0).map(|x| x.1))
            .min()
            .unwrap_or(0);
        let (_, layer, w, _) = tp[0].clone();
        let g = lines.geometry(layer)?;
        let seg = format!("track/{}", tp[0].0);
        if !g.in_range(w as f64, Some(gap as f64)) {
            let model = g.diff(w as f64, gap as f64).0;
            b.out_of_range.push(OutOfRange {
                segment: seg.clone(),
                model: model.name().into(),
                range: model.range().into(),
            });
        }
        let geometry = g.scaled(NM);
        if b.eeff == 1.0 {
            b.eeff = geometry.coupled(w as f64 * NM, gap as f64 * NM).eeff_odd;
        }
        let run = |geometry: Geometry, len: f64, b: &mut Built| {
            let e = Element::Coupled {
                geometry,
                w: w as f64 * NM,
                s: gap as f64 * NM,
                len: len * NM,
                loss: lines.loss[layer],
            };
            b.along.push(Along {
                segment: seg.clone(),
                start_nm: 0.0,
                len_nm: len,
                start_s: 0.0,
                delay_s: e.delay(),
            });
            b.elements.push(e);
        };
        // A share of the run over a void runs against the next plane out,
        // in the middle of the run (the `p` half's track judges it).
        let share = lines.void_share(cx, &tp[0].0, layer);
        match lines.far.get(layer).copied().flatten() {
            Some(far) if share > 0.0 => {
                let v = lc * share;
                let c = (lc - v) / 2.0;
                b.notes.push(format!(
                    "{seg}: {:.0} % of the pair's run lies over no reference copper, run against the next plane out",
                    share * 100.0
                ));
                run(geometry, c, b);
                run(far.scaled(NM), v, b);
                run(geometry, c, b);
            }
            _ => run(geometry, lc, b),
        }
        let rest = |ts: &[(Id, usize, i64, f64)]| -> f64 {
            (ts.iter().map(|t| t.3).sum::<f64>() - lc).max(0.0)
        };
        let (rp, rq) = (rest(&tp), rest(&tq));
        if rp > 1.0 || rq > 1.0 {
            let leg = |r: f64, t: &(Id, usize, i64, f64)| -> Result<Vec<Element>> {
                if r <= 1.0 {
                    return Ok(Vec::new());
                }
                let g = lines.geometry(t.1)?.scaled(NM);
                Ok(vec![Element::Line {
                    geometry: g,
                    w: t.2 as f64 * NM,
                    len: r * NM,
                    loss: lines.loss[t.1],
                }])
            };
            let (lp, lq) = (leg(rp, &tp[0])?, leg(rq, &tq[0])?);
            let delay = lp.iter().map(Element::delay).sum();
            b.along.push(Along {
                segment: format!("track/{}", tp.last().expect("a track").0),
                start_nm: 0.0,
                len_nm: rp,
                start_s: 0.0,
                delay_s: delay,
            });
            b.elements.push(Element::Legs(lp, lq));
        }
        // Stubs hanging in a coupled group hang on its legs.
        let stubs = |steps: &[Step], idx: &[usize]| -> Vec<usize> {
            idx.iter()
                .copied()
                .filter(|k| matches!(steps[*k], Step::Stub { .. }))
                .collect()
        };
        let (sp, sq) = (stubs(ps, ip), stubs(qs, iq));
        if !sp.is_empty() || !sq.is_empty() {
            let p = chain(ps, &sp, pn, b, false)?;
            let q = chain(qs, &sq, qn, b, false)?;
            b.elements.push(Element::Legs(p, q));
        }
    }
    Ok(())
}

/// An end's part as its Touchstone block, its ports in the chain's
/// order: side `a` then `b` at the `from` end, `b` then `a` at the `to`
/// end, each side in the end's pads' order.
fn end_block(
    cx: &Ctx,
    occs: &mut Option<crate::netlist::Netlist>,
    end: &End,
    from: bool,
    b: &mut Built,
) -> Result<(Element, Along)> {
    let refs: Vec<(&str, &str)> = end.pads.iter().filter_map(|p| p.split_once('/')).collect();
    let refdes = refs[0].0;
    if refs.iter().any(|r| r.0 != refdes) {
        return Err(invalid(
            "an end with a model has its pads on one part".into(),
            &cx.reference,
        ));
    }
    if occs.is_none() {
        *occs = Some(crate::netlist::flatten(cx.p, &cx.file.design)?);
    }
    let n = occs.as_ref().expect("flattened");
    let o = n
        .occurrences
        .iter()
        .find(|o| o.refdes.as_deref() == Some(refdes))
        .ok_or_else(|| invalid(format!("the design has no part {refdes}"), &cx.reference))?;
    let comp =
        cx.p.conn
            .blocks
            .get(&o.block)
            .and_then(|bl| bl.components.get(&o.component))
            .and_then(|c| c.item.as_ref().ok())
            .ok_or_else(|| invalid(format!("{refdes}'s component doesn't read"), &cx.reference))?;
    let lc = cx.p.libcomp(SELF, &comp.of)?;
    let lib = cx.p.home(&comp.of)?;
    let si = lc.si.as_ref().ok_or_else(|| {
        invalid(
            format!("{refdes}'s library component has no si binding, so it can't sit in the channel as a model"),
            &cx.reference,
        )
    })?;
    let f = lib.touchstone.get(&si.file).ok_or_else(|| {
        invalid(
            format!("no Touchstone file {} for {refdes}", si.file),
            &cx.reference,
        )
    })?;
    let path = super::binding::path(lib, &si.file);
    let read = f
        .read
        .as_ref()
        .map_err(|e| super::binding::read_fault(e, &path).error)?;
    let port = |pad: &str, side: crate::libcomp::Side| -> Result<usize> {
        let pin = o
            .pins
            .iter()
            .find(|p| p.pads.iter().any(|x| x == pad))
            .map(|p| p.number.clone())
            .ok_or_else(|| invalid(format!("{refdes} has no pad {pad}"), &cx.reference))?;
        si.ports
            .iter()
            .position(|p| p.pin == pin && p.side == side)
            .ok_or_else(|| {
                Error::new(
                    Code::SiPortMap,
                    format!("{refdes}'s si binding has no port at pin {pin} facing {side:?}"),
                )
                .with("pin", pin)
                .with("file", &path)
            })
    };
    use crate::libcomp::Side;
    let mut a = Vec::new();
    let mut bb = Vec::new();
    for (_, pad) in &refs {
        a.push(port(pad, Side::A)?);
        bb.push(port(pad, Side::B)?);
    }
    if a.len() + bb.len() != f.ports {
        return Err(invalid(
            format!(
                "{refdes}'s {}-port file has ports the end doesn't reach",
                f.ports
            ),
            &cx.reference,
        ));
    }
    let order: Vec<usize> = if from {
        a.into_iter().chain(bb).collect()
    } else {
        bb.into_iter().chain(a).collect()
    };
    let net = read
        .network
        .reorder(&order)
        .map_err(|e| invalid(e.to_string(), &cx.reference))?;
    b.files.push((path, f.blake3.clone()));
    let e = Element::Block(net);
    let along = Along {
        segment: refdes.to_owned(),
        start_nm: 0.0,
        len_nm: 0.0,
        start_s: 0.0,
        delay_s: e.delay(),
    };
    Ok((e, along))
}

/// The one-way delay of `len` nm of line at `eeff`.
pub fn delay_of(len_nm: f64, eeff: f64) -> f64 {
    len_nm * NM * ryu_math::sqrt(eeff) / C0
}
