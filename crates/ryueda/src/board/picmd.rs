//! `board pi run` (design 1144, ryueda 12.E): each rail of a board
//! resolved from its intent and `pi.*` rules, solved
//! ([`super::pi::run`]) and judged, and each decoupling capacitor's loop
//! measured.

use super::drc::{Finding, finding, unique};
use super::pi::{self, Load, NotRun, Rail, tap};
use super::shapes::{BoardShapes, PadInfo};
use super::stackup::{self, Stackup};
use crate::error::{Code, Error, Result};
use crate::fault::Severity;
use crate::id::Id;
use crate::netlist::Netlist;
use crate::project::{Project, SELF};
use crate::session::Session;
use ryu_board::geom::Point;
use ryu_copper::pi::Tap;
use ryu_doc::units::Dim;
use serde_json::{Value, json};

/// The codes `board pi run` gives: their waivers are never DRC's to call
/// unused.
pub const FINDINGS: [Code; 5] = [
    Code::PiIrDrop,
    Code::PiCurrentDensity,
    Code::PiDecouplingFar,
    Code::PiNoData,
    Code::PiUnconverged,
];

fn local(p: &PadInfo) -> &str {
    p.reference
        .split_once(':')
        .map_or(p.reference.as_str(), |x| x.1)
}

fn pads_on<'a>(s: &'a BoardShapes, net: &str) -> Vec<&'a PadInfo> {
    s.pads
        .iter()
        .filter(|p| p.net.as_deref() == Some(net))
        .collect()
}

/// A rail as written: its net's name, its voltage, whether it is ground.
struct RailNet {
    index: usize,
    /// The net's key on the board (`rail:v3v3`): what shapes and rules
    /// name it by.
    key: String,
    name: String,
    volts: Option<f64>,
    current: Option<f64>,
    ground: bool,
}

fn rail_nets(p: &Project, design: &Id, nl: &Netlist) -> Vec<RailNet> {
    nl.nets
        .iter()
        .enumerate()
        .filter_map(|(index, n)| {
            let r = p.conn.rails.get(n.rail.as_ref()?)?.item.as_ref().ok()?;
            let volts = pi::rail_volts(r.voltage.as_deref());
            let current = r
                .current
                .as_deref()
                .and_then(|t| crate::si::channel::quantity(t, Dim::CURRENT));
            Some(RailNet {
                index,
                key: super::occ::local(design, &n.id),
                name: n.name.clone(),
                volts,
                current,
                ground: pi::is_ground(&r.name, volts) || pi::is_ground(&n.name, volts),
            })
        })
        .collect()
}

/// Each power-input pin's pads on net `index`, as `REF/PAD`, with the
/// occurrence it is of.
fn power_inputs(nl: &Netlist, index: usize) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for (k, o) in nl.occurrences.iter().enumerate() {
        let Some(r) = &o.refdes else { continue };
        for pin in &o.pins {
            if pin.net == Some(index) && pin.ty == Some(crate::symbol::PinType::PowerIn) {
                out.extend(pin.pads.iter().map(|pad| (format!("{r}/{pad}"), k)));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// What occurrence `o`'s component declares it draws (`pi.current` in its
/// parameters, over its library component's), A.
fn declared(p: &Project, o: &crate::netlist::Occurrence) -> Option<f64> {
    let c = p
        .conn
        .blocks
        .get(&o.block)?
        .components
        .get(&o.component)?
        .item
        .as_ref()
        .ok()?;
    let text = match c.parameters.get(CURRENT_PARAMETER) {
        Some(t) => t.clone(),
        None => p
            .libcomp(SELF, &c.of)
            .ok()?
            .parameters
            .get(CURRENT_PARAMETER)?
            .clone(),
    };
    crate::si::channel::quantity(&text, Dim::CURRENT).filter(|a| *a > 0.0)
}

/// The component parameter a load's current is declared in.
pub const CURRENT_PARAMETER: &str = "pi.current";

/// A rail's sources and loads, or what it lacks.
fn resolve(
    p: &Project,
    s: &BoardShapes,
    nl: &Netlist,
    r: &RailNet,
    sources: &[String],
    loads: &[String],
) -> std::result::Result<Rail, &'static str> {
    let volts = r.volts.ok_or("no_voltage")?;
    let n = s.n();
    let on = pads_on(s, &r.key);
    let pad = |name: &str| on.iter().find(|p| local(p) == name).copied();
    let srcs: Vec<(String, Tap)> = sources
        .iter()
        .filter_map(|x| pad(x).map(|p| (x.clone(), tap(p, n))))
        .collect();
    if srcs.is_empty() {
        return Err("no_source");
    }
    // Each load's current: its own (`REF/PAD=CURRENT`), else its
    // component's `pi.current` shared by its power-input pads on the rail,
    // else a share of the rail's current.
    let inputs = power_inputs(nl, r.index);
    let of_component = |name: &str| -> Option<f64> {
        let (_, k) = inputs.iter().find(|x| x.0 == name)?;
        let amps = declared(p, &nl.occurrences[*k])?;
        let count = inputs.iter().filter(|x| x.1 == *k).count();
        Some(amps / count as f64)
    };
    let mut given: Vec<(String, Option<f64>)> = loads
        .iter()
        .filter_map(|x| {
            let (name, amps) = match x.split_once('=') {
                Some((a, b)) => (a, crate::si::channel::quantity(b, Dim::CURRENT)),
                None => (x.as_str(), None),
            };
            pad(name).map(|_| (name.to_string(), amps.or_else(|| of_component(name))))
        })
        .collect();
    if given.is_empty() {
        given = inputs
            .iter()
            .filter(|x| pad(&x.0).is_some())
            .map(|x| (x.0.clone(), of_component(&x.0)))
            .collect();
    }
    if given.is_empty() {
        return Err("no_load");
    }
    let open = given.iter().filter(|x| x.1.is_none()).count();
    let share = if open == 0 {
        0.0
    } else {
        r.current.ok_or("no_current")? / open as f64
    };
    let loads = given
        .into_iter()
        .map(|(name, amps)| Load {
            tap: tap(pad(&name).expect("on the net"), n),
            pad: name,
            amps: amps.unwrap_or(share),
            shared: amps.is_none(),
        })
        .collect();
    Ok(Rail {
        net: r.key.clone(),
        name: r.name.clone(),
        volts,
        sources: srcs,
        loads,
    })
}

/// The rails with everything PI solves one by: a voltage, a source pad,
/// loads and their currents (ryueda 16.H). A rail with no source named
/// costs nothing.
pub(crate) fn resolved(
    p: &Project,
    s: &BoardShapes,
    nl: &Netlist,
    design: &Id,
    rules: &super::rules::Rules,
) -> Vec<Rail> {
    if p.conn.rails.is_empty() {
        return Vec::new();
    }
    rail_nets(p, design, nl)
        .iter()
        .filter(|r| !r.ground)
        .filter_map(|r| {
            let rule = rules.pi_of(&r.key);
            if rule.sources.is_empty() {
                return None;
            }
            resolve(p, s, nl, r, &rule.sources, &rule.loads).ok()
        })
        .collect()
}

/// An idiom's part placed beside the part it serves, in one instance of
/// its block (ryueda 12.E's decoupling, 16.H's lint): the idiom's kind,
/// the part's and the served part's occurrences (by their references,
/// the design's prefix dropped) and the pin it serves, with that pin's
/// pads; `None` for a crystal's load capacitor, which serves the crystal.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Served {
    pub kind: ryusch::layout::IdiomKind,
    pub part: String,
    pub served: String,
    pub pin: Option<(String, Vec<String>)>,
}

/// What a design's schematic says of parts placed beside others: its
/// [`Served`] pairs, and every pin a decoupling capacitor could serve, by
/// part with its number and pads ([`placed`] chooses among them).
#[derive(Debug, Default)]
pub(crate) struct Idioms {
    pub pairs: std::sync::Arc<Vec<Served>>,
    pub supplied: Vec<(String, (String, Vec<String>))>,
}

/// A design's [`Idioms`], kept in the project's memo while the project
/// holds the design and its netlist (as the occurrences are): finding them
/// builds each block's schematic.
pub(crate) struct HeldServed {
    token: crate::project::DesignToken,
    netlist: std::sync::Arc<Netlist>,
    idioms: std::sync::Arc<Idioms>,
}

/// The idioms whose parts are judged at the pin they serve.
const SERVED: [ryusch::layout::IdiomKind; 5] = [
    ryusch::layout::IdiomKind::Decoupling,
    ryusch::layout::IdiomKind::PullUp,
    ryusch::layout::IdiomKind::PullDown,
    ryusch::layout::IdiomKind::SeriesTermination,
    ryusch::layout::IdiomKind::Crystal,
];

/// The schematic's idioms (`ryusch::idiom::find`, as its layout finds
/// them, the layout's idiom choices taken) of [`SERVED`]'s kinds, each
/// part with the occurrence and pin it serves in the same instance of its
/// block: decoupling capacitors, pulls and terminations at their anchor
/// pin, a crystal's load capacitors at the crystal. From the memo while
/// `p` holds the design `nl` was flattened from.
fn idioms(p: &Project, nl: &std::sync::Arc<Netlist>) -> std::sync::Arc<Idioms> {
    if let Some(h) = p.memo.served(&nl.design)
        && h.token.holds(p)
        && std::sync::Arc::ptr_eq(&h.netlist, nl)
    {
        return h.idioms.clone();
    }
    let _s = crate::profile::stage("served");
    let idioms = std::sync::Arc::new(find_idioms(p, nl));
    p.memo.put_served(
        &nl.design,
        std::sync::Arc::new(HeldServed {
            token: crate::project::DesignToken::of(p),
            netlist: nl.clone(),
            idioms: idioms.clone(),
        }),
    );
    idioms
}

fn find_idioms(p: &Project, nl: &Netlist) -> Idioms {
    use ryusch::layout::IdiomKind;
    let mut out = Vec::new();
    let mut supplied = Vec::new();
    let blocks: std::collections::BTreeSet<&Id> = nl.occurrences.iter().map(|o| &o.block).collect();
    let local = |o: &crate::netlist::Occurrence| super::occ::local(&nl.design, &o.reference);
    for bid in blocks {
        let Some(files) = p.conn.blocks.get(bid) else {
            continue;
        };
        let Ok(built) = crate::schem::build(p, files) else {
            continue;
        };
        let choices = ryusch::instr::resolve(&built.input)
            .map(|r| r.idiom)
            .unwrap_or_default();
        let component = |k: usize| match built.of.get(k) {
            Some(crate::schem::Of::Unit { component, .. }) => Some(component),
            _ => None,
        };
        for (q, k) in ryusch::idiom::decoupled_pins(&built.input) {
            let Some(part) = component(q) else { continue };
            let number = &built.input.parts[q].pins[k].number;
            for o in nl.occurrences.iter() {
                if &o.block == bid
                    && &o.component == part
                    && let Some(pin) = o.pins.iter().find(|x| &x.number == number)
                {
                    supplied.push((local(o), (number.clone(), pin.pads.clone())));
                }
            }
        }
        for i in ryusch::idiom::find(&built.input, &choices) {
            if !SERVED.contains(&i.kind) {
                continue;
            }
            // Each part and what it serves: the anchor's part and pin, or
            // for a crystal, its load capacitors and the crystal.
            let mut each: Vec<(usize, usize, Option<String>)> = Vec::new();
            if i.kind == IdiomKind::Crystal {
                let Some(&y) = i.parts.first() else { continue };
                each.extend(i.parts[1..].iter().map(|&c| (c, y, None)));
            } else {
                let Some((q, k)) = i.anchor else { continue };
                let number = built.input.parts[q].pins[k].number.clone();
                let parts = if i.kind == IdiomKind::Decoupling {
                    &i.parts[..i.parts.len().min(1)]
                } else {
                    &i.parts[..]
                };
                each.extend(parts.iter().map(|&c| (c, q, Some(number.clone()))));
            }
            for (c, q, number) in each {
                let (Some(part), Some(served)) = (component(c), component(q)) else {
                    continue;
                };
                // Each instance of the block: the part's occurrence and
                // the served part's beside it.
                for o in nl.occurrences.iter() {
                    if &o.block != bid || &o.component != part {
                        continue;
                    }
                    let at = o.reference.rsplit_once('/').map_or("", |x| x.0);
                    let Some(s) = nl.occurrences.iter().find(|x| {
                        &x.block == bid
                            && &x.component == served
                            && x.reference.rsplit_once('/').map_or("", |y| y.0) == at
                    }) else {
                        continue;
                    };
                    let pin = match &number {
                        Some(n) => {
                            let Some(pin) = s.pins.iter().find(|x| &x.number == n) else {
                                continue;
                            };
                            Some((n.clone(), pin.pads.clone()))
                        }
                        None => None,
                    };
                    out.push(Served {
                        kind: i.kind,
                        part: local(o),
                        served: local(s),
                        pin,
                    });
                }
            }
        }
    }
    out.sort();
    out.dedup();
    supplied.sort();
    supplied.dedup();
    Idioms {
        pairs: std::sync::Arc::new(out),
        supplied,
    }
}

/// The [`Served`] pairs of a design on its board `s`.
pub(crate) fn served(
    p: &Project,
    nl: &std::sync::Arc<Netlist>,
    s: &BoardShapes,
) -> std::sync::Arc<Vec<Served>> {
    placed(&idioms(p, nl), s)
}

/// The schematic's pairs as the board stands (#2787): the schematic shares
/// a rail's decoupling capacitors out by name, so here they serve its pins
/// again by where they are ([`by_place`]), among every active part's on
/// the rail. Every other idiom, and a capacitor or pin with no pad placed,
/// is as it was.
fn placed(of: &Idioms, s: &BoardShapes) -> std::sync::Arc<Vec<Served>> {
    use std::collections::{BTreeMap, HashMap};
    let served = &of.pairs;
    let decoupling = |x: &&Served| x.kind == ryusch::layout::IdiomKind::Decoupling;
    let mut pads: HashMap<&str, Vec<&PadInfo>> = HashMap::new();
    for x in served.iter().filter(decoupling) {
        pads.entry(x.part.as_str()).or_default();
    }
    if pads.is_empty() {
        return served.clone();
    }
    for (part, _) in &of.supplied {
        pads.entry(part.as_str()).or_default();
    }
    for p in s.pads.iter().filter(|p| p.hole.is_none()) {
        if let Some(of) = pads.get_mut(p.occurrence.as_str()) {
            of.push(p);
        }
    }
    // Each rail's pins: where, whose, and which.
    type Pin<'a> = (&'a str, &'a (String, Vec<String>));
    let mut rails: BTreeMap<&str, (Vec<Point>, Vec<Pin>)> = BTreeMap::new();
    for (part, pin) in &of.supplied {
        let pad = (pin.1.iter())
            .flat_map(|n| pads[part.as_str()].iter().filter(move |p| &p.pad == n))
            .find(|p| p.net.is_some());
        if let Some((pad, net)) = pad.and_then(|p| Some((p, p.net.as_deref()?))) {
            let rail = rails.entry(net).or_default();
            rail.0.push(pad.at);
            rail.1.push((part, pin));
        }
    }
    // The capacitors between each rail and one other net: their places in
    // the list and on the board, and the pins they were given.
    type Caps = (Vec<usize>, Vec<Point>, Vec<usize>);
    let mut groups: BTreeMap<(&str, &str), Caps> = BTreeMap::new();
    for (i, x) in served.iter().enumerate().filter(|(_, x)| decoupling(x)) {
        let own = &pads[x.part.as_str()];
        for on in own {
            let other = (own.iter())
                .filter_map(|p| p.net.as_deref())
                .find(|n| Some(*n) != on.net.as_deref());
            let Some((net, other)) = on.net.as_deref().zip(other) else {
                continue;
            };
            let Some(was) = rails.get(net).and_then(|r| {
                (r.1.iter())
                    .position(|(part, pin)| *part == x.served && Some(*pin) == x.pin.as_ref())
            }) else {
                continue;
            };
            let g = groups.entry((net, other)).or_default();
            g.0.push(i);
            g.1.push(on.at);
            g.2.push(was);
            break;
        }
    }
    let mut out: Option<Vec<Served>> = None;
    for ((net, _), (places, caps, was)) in groups {
        let (at, pins) = &rails[net];
        let mut parts: Vec<&str> = pins.iter().map(|p| p.0).collect();
        parts.dedup();
        let part: Vec<usize> = (pins.iter())
            .map(|p| parts.binary_search(&p.0).expect("in order"))
            .collect();
        let mut now = was.clone();
        by_place(&caps, at, &part, &mut now);
        for (k, i) in places.into_iter().enumerate() {
            if now[k] != was[k] {
                let x = &mut out.get_or_insert_with(|| served.to_vec())[i];
                let (part, pin) = pins[now[k]];
                (x.served, x.pin) = (part.to_owned(), Some(pin.clone()));
            }
        }
    }
    match out {
        None => served.clone(),
        Some(mut v) => {
            v.sort();
            std::sync::Arc::new(v)
        }
    }
}

/// How far a capacitor may stand from a pin, straight, before a trade that
/// brings it nearer is worth making: what lint's loops may be by default.
/// The loop is through copper, so never shorter. It is this length whatever
/// limits a board's rules and lint have, so that they all name one pin.
const FAR_NM: u64 = 5_000_000;

/// Which pin each capacitor serves (`of`, by index into `pins`), by where
/// they stand, `part` saying whose each pin is. A part gets a capacitor
/// before any gets a second, as in the schematic, and a capacitor serves
/// its part's nearest pin: which of a part's pins each is for, only the
/// distance can say.
///
/// Shared out first, the nearest pair first: each capacitor asks for its
/// nearest pin and then the next, a part keeping the nearest that asked,
/// until no part could get a nearer one; those over go to their nearest. Then changed until no
/// change helps: two trade parts only where fewer of them are then past
/// [`FAR_NM`], so none is taken from the pin it stands by to bring another
/// nearer but still far; and one goes to a nearer part that has none, or if
/// it isn't its own part's only one. A trade leaves fewer far and a move
/// one nearer, so it ends; taken in the capacitors' order, it is the same
/// everywhere.
fn by_place(caps: &[Point], pins: &[Point], part: &[usize], of: &mut [usize]) {
    let near = Nearby::of(caps, pins, part);
    near.share(of);
    near.settle(of);
}

/// A rail's capacitors and pins, the pins also from left to right and by
/// part.
struct Nearby<'a> {
    caps: &'a [Point],
    pins: &'a [Point],
    part: &'a [usize],
    of_part: Vec<Vec<usize>>,
    along: Vec<(i64, usize)>,
}

impl<'a> Nearby<'a> {
    fn of(caps: &'a [Point], pins: &'a [Point], part: &'a [usize]) -> Self {
        let mut of_part = vec![Vec::new(); part.iter().max().map_or(0, |m| m + 1)];
        for (k, p) in part.iter().enumerate() {
            of_part[*p].push(k);
        }
        let mut along: Vec<(i64, usize)> = pins.iter().enumerate().map(|(k, p)| (p.x, k)).collect();
        along.sort_unstable();
        Nearby {
            caps,
            pins,
            part,
            of_part,
            along,
        }
    }

    /// How far a capacitor is from a pin, squared; past 3 m is all one.
    fn d2(&self, c: usize, pin: usize) -> u64 {
        let ax = |a: i64, b: i64| a.abs_diff(b).min(3_000_000_000).pow(2);
        ax(self.caps[c].x, self.pins[pin].x) + ax(self.caps[c].y, self.pins[pin].y)
    }

    /// The nearest of some pins, and how far.
    fn nearest(&self, c: usize, pins: impl Iterator<Item = usize>) -> (u64, usize) {
        (pins.map(|p| (self.d2(c, p), p)).min()).expect("a rail and a part have pins")
    }

    /// The pins from `least` up to `d2` from a capacitor, nearest first.
    fn within(&self, c: usize, least: u64, d2: u64) -> Vec<(u64, usize)> {
        let (x, r) = (self.caps[c].x, d2.isqrt() as i64 + 1);
        let from = self.along.partition_point(|a| a.0 < x - r);
        let mut out: Vec<(u64, usize)> = (self.along[from..].iter())
            .take_while(|a| a.0 <= x + r)
            .map(|a| (self.d2(c, a.1), a.1))
            .filter(|a| (least..d2).contains(&a.0))
            .collect();
        out.sort_unstable();
        out
    }

    fn share(&self, of: &mut [usize]) {
        // What each has yet to ask, nearest last, within a distance that
        // grows when it has asked them all.
        let mut asks: Vec<(u64, Vec<(u64, usize)>)> = vec![(0, Vec::new()); of.len()];
        // Each part's capacitor: how far, which, and from which pin.
        let mut held: Vec<Option<(u64, usize, usize)>> = vec![None; self.of_part.len()];
        let mut open = held.len();
        // The farthest any part's is, once each has one: they only get
        // nearer, so no pin farther than that is worth asking.
        let mut most = u64::MAX;
        let mut free: Vec<usize> = (0..of.len()).rev().collect();
        while let Some(c) = free.pop() {
            let (reach, left) = &mut asks[c];
            while left.is_empty() && *reach <= most && *reach < u64::MAX {
                let last = *reach;
                // 2 mm, then four times as far.
                *reach = (last.saturating_mul(16)).max(4_000_000_000_000);
                if most < u64::MAX {
                    *reach = most + 1;
                }
                *left = self.within(c, last, *reach);
                left.reverse();
            }
            // All of them asked: one over.
            let Some((d, pin)) = left.pop().filter(|a| a.0 <= most) else {
                continue;
            };
            let holds = &mut held[self.part[pin]];
            match holds.replace((d, c, pin)) {
                None => {
                    open -= 1;
                    if open == 0 {
                        most = held.iter().flatten().map(|h| h.0).max().unwrap_or(0);
                    }
                }
                Some(h) if h < (d, c, pin) => {
                    *holds = Some(h);
                    free.push(c);
                }
                Some(h) => free.push(h.1),
            }
        }
        let mut whose: Vec<Option<usize>> = vec![None; of.len()];
        for (_, c, pin) in held.into_iter().flatten() {
            whose[c] = Some(pin);
        }
        for (c, pin) in whose.into_iter().enumerate() {
            of[c] = pin.unwrap_or_else(|| self.nearest(c, 0..self.pins.len()).1);
        }
    }

    fn settle(&self, of: &mut [usize]) {
        let mut on: Vec<Vec<usize>> = vec![Vec::new(); self.of_part.len()];
        for (c, pin) in of.iter().enumerate() {
            on[self.part[*pin]].push(c);
        }
        // Whether some part has none: as no part's last one goes but to
        // such a part, that stays so, or stays not.
        let short = on.iter().any(Vec::is_empty);
        loop {
            let mut changed = false;
            for c in 0..of.len() {
                // Only a nearer pin can be worth a change, and where this
                // one may only trade, only a near one for its far one: a
                // trade that brings the other near is found from the other.
                let now = self.d2(c, of[c]);
                let trades = !short && on[self.part[of[c]]].len() == 1;
                let most = match (trades, now > FAR_NM.pow(2)) {
                    (true, true) => FAR_NM.pow(2) + 1,
                    (true, false) => continue,
                    (false, _) => now,
                };
                for (there, pin) in self.within(c, 0, most) {
                    let (from, to) = (self.part[of[c]], self.part[pin]);
                    let free = from == to || on[from].len() > 1 || on[to].is_empty();
                    let trade = (on[to].iter().copied())
                        .map(|o| (o, self.nearest(o, self.of_part[from].iter().copied())))
                        .find(|(o, (after, _))| {
                            let far = |a: u64, b: u64| {
                                [a, b].iter().filter(|d| **d > FAR_NM.pow(2)).count()
                            };
                            far(there, *after) < far(now, self.d2(*o, of[*o]))
                        });
                    if !free && trade.is_none() {
                        continue;
                    }
                    on[from].retain(|x| *x != c);
                    if let (false, Some((o, (_, back)))) = (free, trade) {
                        on[to].retain(|x| *x != o);
                        on[from].push(o);
                        of[o] = back;
                    }
                    on[to].push(c);
                    of[c] = pin;
                    changed = true;
                    break;
                }
            }
            if !changed {
                return;
            }
        }
    }
}

/// The design's decoupling pairs as the board stands ([`served`]): each
/// capacitor's occurrence, and the
/// occurrence and pin number it serves.
fn decouplers(
    p: &Project,
    s: &BoardShapes,
    nl: &std::sync::Arc<Netlist>,
) -> Vec<(usize, usize, String)> {
    let at: std::collections::BTreeMap<String, usize> = nl
        .occurrences
        .iter()
        .enumerate()
        .map(|(i, o)| (super::occ::local(&nl.design, &o.reference), i))
        .collect();
    let mut out: Vec<(usize, usize, String)> = served(p, nl, s)
        .iter()
        .filter(|s| s.kind == ryusch::layout::IdiomKind::Decoupling)
        .filter_map(|s| {
            let (n, _) = s.pin.as_ref()?;
            Some((*at.get(&s.part)?, *at.get(&s.served)?, n.clone()))
        })
        .collect();
    out.sort();
    out
}

/// Each decoupling capacitor's loop judged against `limit(net)`: from the
/// pin it serves through its supply's copper to its pad there, and from
/// its other pad through that net's copper to the nearest via on it.
fn decoupling(
    p: &Project,
    s: &BoardShapes,
    st: &Stackup,
    nl: &std::sync::Arc<Netlist>,
    rails: &[RailNet],
    board: &str,
    limit: impl Fn(&str) -> (i64, i64),
) -> (Vec<Value>, Vec<Finding>) {
    let mut out = Vec::new();
    let mut findings = Vec::new();
    let mut graphs: std::collections::BTreeMap<String, Option<ryu_copper::pi::Paths>> =
        std::collections::BTreeMap::new();
    let key_of = |index: usize| -> Option<String> {
        rails
            .iter()
            .find(|r| r.index == index)
            .map(|r| r.key.clone())
            .or_else(|| {
                nl.nets
                    .get(index)
                    .map(|x| super::occ::local(&nl.design, &x.id))
            })
    };
    let name_of = |index: usize| nl.nets.get(index).map_or(String::new(), |x| x.name.clone());
    for (ci, si, number) in decouplers(p, s, nl) {
        let (cap, served) = (&nl.occurrences[ci], &nl.occurrences[si]);
        let (Some(refdes), Some(sref)) = (&cap.refdes, &served.refdes) else {
            continue;
        };
        let Some(spin) = served.pins.iter().find(|x| x.number == number) else {
            continue;
        };
        let Some(supply) = spin.net else { continue };
        let Some(spad) = spin.pads.first() else {
            continue;
        };
        let pin = format!("{sref}/{spad}");
        // The capacitor's pad on the supply, and its other one.
        let mut on = None;
        let mut other = None;
        for x in &cap.pins {
            for pad in &x.pads {
                if x.net == Some(supply) {
                    on = on.or(Some(pad.clone()));
                } else if let Some(net) = x.net {
                    other = other.or(Some((pad.clone(), net)));
                }
            }
        }
        let (Some(cpad), Some((gpad, ground))) = (on, other) else {
            continue;
        };
        let (Some(skey), Some(gkey)) = (key_of(supply), key_of(ground)) else {
            continue;
        };
        let find = |net: &str, name: &str| pads_on(s, net).into_iter().find(|x| local(x) == name);
        let (Some(pp), Some(cs), Some(cg)) = (
            find(&skey, &pin),
            find(&skey, &format!("{refdes}/{cpad}")),
            find(&gkey, &format!("{refdes}/{gpad}")),
        ) else {
            continue;
        };
        let rail = name_of(supply);
        let (lim, t_mc) = limit(&skey);
        // Distances don't depend on the copper's conductance: each net's
        // graph is built once.
        for key in [&skey, &gkey] {
            if !graphs.contains_key(key) {
                let c = pi::copper(s, st, key, t_mc, pi::CELL_NM);
                graphs.insert(
                    key.clone(),
                    ryu_copper::pi::Paths::new(&c.problem, &c.spans),
                );
            }
        }
        let supply_nm = graphs[&skey]
            .as_ref()
            .and_then(|g| supply_half(g, s.n(), pp, cs, f64::INFINITY).way());
        let return_nm = graphs[&gkey]
            .as_ref()
            .and_then(|g| return_half(g, s, cg, None, f64::INFINITY).way());
        let mut v = json!({"capacitor": refdes, "pin": pin, "rail": rail,
                           "supply_nm": supply_nm.map(|x| x.round() as i64),
                           "return_nm": return_nm.map(|x| x.round() as i64),
                           "limit_nm": lim});
        if let (Some(a), Some(b)) = (supply_nm, return_nm) {
            v["loop_nm"] = json!((a + b).round() as i64);
        }
        findings.extend(pi::decoupling_far(
            board, refdes, &pin, &rail, lim, supply_nm, return_nm,
        ));
        out.push(v);
    }
    (out, findings)
}

/// A decoupling capacitor's loop in halves, nanometres, as PI measures
/// it (ryueda 12.E) and board lint judges it (16.H): from the served pin
/// `pin` through the supply's copper to the capacitor's pad on it `cs`
/// ([`supply_half`]), and from its other pad `cg` through that net's
/// copper to the nearest via on it ([`return_half`]). No way for a half no
/// copper joins, or longer than `most`.
pub(crate) fn supply_half(
    copper: &ryu_copper::pi::Paths,
    n: usize,
    pin: &PadInfo,
    cs: &PadInfo,
    most: f64,
) -> ryu_copper::pi::Found {
    copper.search(tap(pin, n), &[tap(cs, n)], most)
}

/// The other half ([`supply_half`]), to a via within `window` when given.
pub(crate) fn return_half(
    copper: &ryu_copper::pi::Paths,
    s: &BoardShapes,
    cg: &PadInfo,
    window: Option<ryu_board::geom::Rect>,
    most: f64,
) -> ryu_copper::pi::Found {
    let from = tap(cg, s.n());
    let vias: Vec<Tap> = s
        .vias
        .iter()
        .filter(|v| cg.net.as_deref() == Some(v.net.as_str()))
        .filter(|v| {
            window.is_none_or(|w| {
                (w.min.x..=w.max.x).contains(&v.at.x) && (w.min.y..=w.max.y).contains(&v.at.y)
            })
        })
        .map(|v| Tap {
            at: v.at,
            layer: from.layer,
        })
        .collect();
    copper.search(from, &vias, most)
}

/// A run's rails, decoupling loops, findings (before waivers) and files.
struct Ran {
    rails: Vec<Value>,
    decoupling: Vec<Value>,
    findings: Vec<Finding>,
    files: Vec<Value>,
}

/// `board.pi.run`: a board's rails (or one) solved and judged, and its
/// decoupling loops; with `files`, each rail's CSV and drop maps.
pub fn run(session: &mut Session, board: &str, only: Option<&str>, files: bool) -> Result<Value> {
    let bid: Id = crate::board::cmd::find(session.project(), board)?
        .id
        .clone();
    super::cmd::refuse_unreadable(session.project(), &session.project().boards[&bid])?;
    let ran = ran(session, &bid, only, files)?;
    let mut findings = ran.findings;
    let waivers = session
        .project()
        .boards
        .get(&bid)
        .and_then(|b| b.rules.as_ref())
        .and_then(|r| r.item.as_ref().ok())
        .map(|r| r.waivers.clone())
        .unwrap_or_default();
    drop(crate::board::rules::apply_waivers(
        &mut findings,
        &waivers,
        bid.as_str(),
    ));
    let passed = !findings.iter().any(Finding::is_error);
    let mut v = json!({
        "board": format!("board/{bid}"),
        "rails": ran.rails,
        "decoupling": ran.decoupling,
        "findings": findings,
        "passed": passed,
    });
    if files {
        v["files"] = json!(ran.files);
    }
    Ok(v)
}

/// Every rail's and decoupling loop's findings of a board, before
/// waivers: what `board waive` finds a PI finding among.
pub fn findings(session: &mut Session, bid: &Id) -> Result<Vec<Finding>> {
    Ok(ran(session, bid, None, false)?.findings)
}

/// [`findings`], with each rail's answer (`rail`, `solved`, and why not):
/// what the review brief counts as PI's coverage (ryueda 22.F).
pub fn findings_and_rails(session: &mut Session, bid: &Id) -> Result<(Vec<Finding>, Vec<Value>)> {
    let r = ran(session, bid, None, false)?;
    Ok((r.findings, r.rails))
}

fn ran(session: &mut Session, bid: &Id, only: Option<&str>, files: bool) -> Result<Ran> {
    let bid = bid.clone();
    let check = session.board_check(&bid)?;
    let design = crate::board::cmd::board_of(&session.project().boards[&bid])?
        .design
        .clone();
    let nl = session.netlist(&design)?;
    let p = session.project();
    let file = crate::board::cmd::board_of(&p.boards[&bid])?;
    let st = stackup::of(&p.presets, file);
    let s = &check.shapes;
    let rails = rail_nets(p, &design, &nl);
    // The rail as every command reads a net (ryueda 18.B): by name, ID or
    // `rail:<name>`.
    let named = match only {
        Some(o) => crate::netref::Index::of(&nl)
            .find(o)?
            .map(|n| n.local.clone()),
        None => None,
    };
    if let Some(o) = only
        && !rails
            .iter()
            .any(|r| r.name == o || r.key == o || named.as_deref() == Some(r.key.as_str()))
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!("the board's design has no rail {o}"),
        )
        .with("param", "rail"));
    }
    let b = bid.as_str();
    let mut answers = Vec::new();
    let mut findings = Vec::new();
    let mut out_files = Vec::new();
    for r in rails.iter().filter(|r| {
        !r.ground
            && only.is_none_or(|o| {
                o == r.name || o == r.key || named.as_deref() == Some(r.key.as_str())
            })
    }) {
        let rule = check.rules.pi_of(&r.key);
        let refs = vec![format!("{b}:net:{}", r.key)];
        let rail = match resolve(p, s, &nl, r, &rule.sources, &rule.loads) {
            Ok(x) => x,
            Err(reason) => {
                findings.push(finding(
                    Code::PiNoData,
                    Severity::Warning,
                    b,
                    refs,
                    format!("rail {} isn't solved: {}", r.name, reason.replace('_', " ")),
                    json!({"rail": r.name, "reason": reason, "setup": true,
                           "hint": pi::setup_hint(reason, b, &r.name)}),
                ));
                answers.push(json!({"rail": r.name, "solved": false, "reason": reason}));
                continue;
            }
        };
        let got = pi::run(s, &st, &rail, rule.temperature_mc);
        match got {
            Ok(run) => {
                findings.extend(pi::judge(
                    b,
                    &run,
                    &st,
                    s.n(),
                    rule.drop_max_ppm,
                    rule.rise_max_mc,
                ));
                let mut a = pi::answer(&run);
                a["solved"] = json!(true);
                answers.push(a);
                if files {
                    out_files.extend(rail_files(&run)?);
                }
            }
            Err(NotRun::NoData(reason)) => {
                findings.push(finding(
                    Code::PiNoData,
                    Severity::Warning,
                    b,
                    refs,
                    format!("rail {} isn't solved: {}", r.name, reason.replace('_', " ")),
                    json!({"rail": r.name, "reason": reason, "setup": true,
                           "hint": pi::setup_hint(reason, b, &r.name)}),
                ));
                answers.push(json!({"rail": r.name, "solved": false, "reason": reason}));
            }
            Err(why @ NotRun::Unconverged { reason, .. }) => {
                findings.extend(pi::unconverged(b, &r.key, &r.name, &why));
                answers.push(json!({"rail": r.name, "solved": false, "reason": reason}));
            }
        }
    }
    // Decoupling is the whole board's, so a run of one rail skips it.
    let (caps, dfind) = match only {
        None => decoupling(p, s, &st, &nl, &rails, b, |net| {
            let r = check.rules.pi_of(net);
            (r.decoupling_loop_max_nm, r.temperature_mc)
        }),
        Some(_) => (Vec::new(), Vec::new()),
    };
    findings.extend(dfind);
    Ok(Ran {
        rails: answers,
        decoupling: caps,
        findings: unique(findings),
        files: out_files,
    })
}

/// A rail's files: each load's voltage as CSV, and a drop map per layer.
fn rail_files(run: &pi::RailRun) -> Result<Vec<Value>> {
    let name = run
        .name
        .trim_start_matches('+')
        .replace(['/', '\\', ' '], "_");
    let mut csv = String::from("pad,amps,volts,drop_mv\n");
    for (l, v) in run.loads.iter().zip(&run.solution.loads) {
        match v {
            Some(v) => csv.push_str(&format!(
                "{},{:?},{:?},{:?}\n",
                l.pad,
                l.amps,
                v,
                (run.volts - v) * 1000.0
            )),
            None => csv.push_str(&format!("{},{:?},,\n", l.pad, l.amps)),
        }
    }
    let mut out = vec![json!({"name": format!("pi-{name}.csv"), "text": csv})];
    for (layer, svg) in pi::map_svg(run) {
        out.push(json!({"name": format!("pi-{name}.L{layer}.svg"), "text": svg}));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryusch::layout::IdiomKind;
    use std::sync::Arc;

    const MM: i64 = 1_000_000;

    fn serves(kind: IdiomKind, part: &str, served: &str, pin: &str) -> Served {
        Served {
            kind,
            part: part.into(),
            served: served.into(),
            pin: Some((pin.into(), vec![pin.into()])),
        }
    }

    fn who(v: &[Served]) -> Vec<String> {
        (v.iter())
            .map(|s| format!("{} {}/{}", s.part, s.served, s.pin.as_ref().unwrap().0))
            .collect()
    }

    /// #2787: a buffer, a regulator and a capacitor beside each on one
    /// rail, which the schematic pairs by name, both with the buffer.
    /// Where they stand pairs them rightly, and a third goes to the nearest
    /// pin; other idioms and parts not placed keep what the schematic said.
    #[test]
    fn capacitors_serve_the_pins_they_stand_by() {
        let d = IdiomKind::Decoupling;
        let mut s = crate::board::testing::board(40 * MM, 20 * MM);
        let size = (400_000, 400_000);
        let mut two = |occ: &str, x: i64, pins: [&str; 2], nets: [&str; 2]| {
            for (k, (pin, net)) in pins.into_iter().zip(nets).enumerate() {
                let at = (x * MM, (5 + k as i64) * MM);
                s.smd(occ, pin, at, size, Some(net));
            }
        };
        two("u2", 30, ["14", "7"], ["v5", "gnd"]);
        two("u3", 5, ["1", "2"], ["v5", "gnd"]);
        two("c1", 6, ["1", "2"], ["v5", "gnd"]);
        two("c5", 29, ["2", "1"], ["v5", "gnd"]);
        two("c7", 27, ["1", "2"], ["v5", "gnd"]);
        two("r1", 31, ["1", "2"], ["v5", "gnd"]);
        let pin = |part: &str, n: &str| (part.to_owned(), (n.to_owned(), vec![n.to_owned()]));
        let mut of = Idioms {
            pairs: Arc::new(vec![
                serves(d, "c1", "u2", "14"),
                serves(d, "c5", "u2", "14"),
                serves(d, "c7", "u3", "1"),
                serves(d, "c9", "u2", "14"),
                serves(IdiomKind::PullUp, "r1", "u3", "1"),
            ]),
            supplied: vec![pin("u2", "14"), pin("u3", "1"), pin("u9", "1")],
        };
        let now = placed(&of, &s);
        assert_eq!(
            who(&now),
            ["c1 u3/1", "c5 u2/14", "c7 u2/14", "c9 u2/14", "r1 u3/1"]
        );
        of.pairs = now.clone();
        assert!(Arc::ptr_eq(&placed(&of, &s), &now), "right, it is kept");
        // With nothing by the regulator, one of them is still its own: the
        // nearest to it.
        for p in s.pads.iter_mut().filter(|p| p.occurrence == "c1") {
            p.at.x = 33 * MM;
        }
        assert_eq!(
            who(&placed(&of, &s)),
            ["c1 u2/14", "c5 u2/14", "c7 u3/1", "c9 u2/14", "r1 u3/1"]
        );
    }

    /// A trade is made to bring two capacitors near, and not to bring one
    /// nearer that stays far: that would take C1 from the pin it stands at
    /// (the review of #2887).
    #[test]
    fn a_trade_takes_no_capacitor_from_its_pin_for_nothing() {
        let um = |x: i64, y: i64| Point::new(x * 1000, y * 1000);
        let pins = [um(6_100, 9_200), um(0, 7_700)];
        let mut of = [0, 0];
        by_place(
            &[um(6_100, 9_500), um(19_800, 12_500)],
            &pins,
            &[0, 1],
            &mut of,
        );
        assert_eq!(of, [0, 1], "C2 alone is far");
        // C1 is nearer U1, and only it is near U2 as well: both are near
        // once traded.
        let pins = [um(0, 0), um(5_000, 0)];
        by_place(&[um(1_000, 0), um(-2_000, 0)], &pins, &[0, 1], &mut of);
        assert_eq!(of, [1, 0]);
    }

    /// Seeded rails: as many parts have a capacitor as can, each serves its
    /// part's nearest pin, and no trade of two would leave fewer far.
    #[test]
    fn no_trade_is_left_that_helps() {
        let mut state = 11u64;
        let mut next = |n: i64| {
            state = (state.wrapping_mul(6_364_136_223_846_793_005)).wrapping_add(1);
            ((state >> 33) as i64).rem_euclid(n)
        };
        for case in 0..300 {
            let parts = 1 + next(8) as usize;
            let mut part = Vec::new();
            for p in 0..parts {
                part.extend(vec![p; 1 + next(3) as usize]);
            }
            // A coarse grid, so many distances are equal.
            let mut at = |n: usize| -> Vec<Point> {
                (0..n)
                    .map(|_| Point::new(next(20) * MM, next(20) * MM))
                    .collect()
            };
            let p = at(part.len());
            let c = at(1 + case % 12);
            let mut of = vec![0; c.len()];
            by_place(&c, &p, &part, &mut of);
            let d = |i: usize, k: usize| {
                (c[i].x - p[k].x).pow(2) as u64 + (c[i].y - p[k].y).pow(2) as u64
            };
            let to = |i: usize, q: usize| {
                let pins = (0..p.len()).filter(|k| part[*k] == q);
                pins.map(|k| d(i, k)).min().unwrap()
            };
            let on = |q: usize| of.iter().filter(|k| part[**k] == q).count();
            let held = (0..parts).filter(|q| on(*q) > 0).count();
            assert_eq!(held, parts.min(c.len()), "{case}");
            for i in 0..c.len() {
                let (now, mine) = (d(i, of[i]), part[of[i]]);
                assert_eq!(now, to(i, mine), "{case}: {i}");
                for j in 0..i {
                    let theirs = part[of[j]];
                    let far =
                        |a: u64, b: u64| [a, b].iter().filter(|d| **d > FAR_NM.pow(2)).count();
                    let traded = far(to(i, theirs), to(j, mine));
                    assert!(far(now, d(j, of[j])) <= traded, "{case}: {i} and {j}");
                }
                for q in (0..parts).filter(|q| on(mine) > 1 || on(*q) == 0) {
                    assert!(now <= to(i, q), "{case}: {i} could go to {q}");
                }
            }
        }
    }

    /// Sharing out is the nearest pair first, of a part and a capacitor
    /// with neither taken, worked out the plain way.
    #[test]
    fn sharing_takes_the_nearest_pair_first() {
        let mut state = 5u64;
        let mut next = |n: i64| {
            state = (state.wrapping_mul(6_364_136_223_846_793_005)).wrapping_add(1);
            ((state >> 33) as i64).rem_euclid(n)
        };
        for case in 0..300 {
            let parts = 1 + next(8) as usize;
            let part: Vec<usize> = (0..parts)
                .flat_map(|p| vec![p; 1 + next(3) as usize])
                .collect();
            let mut at = |n: usize| -> Vec<Point> {
                (0..n)
                    .map(|_| Point::new(next(40 * MM), next(40 * MM)))
                    .collect()
            };
            let (pins, caps) = (at(part.len()), at(1 + case % 12));
            let near = Nearby::of(&caps, &pins, &part);
            let mut got = vec![0; caps.len()];
            near.share(&mut got);
            let mut all: Vec<(u64, usize, usize)> = (0..caps.len())
                .flat_map(|c| (0..pins.len()).map(move |p| (c, p)))
                .map(|(c, p)| (near.d2(c, p), c, p))
                .collect();
            all.sort_unstable();
            let mut want: Vec<Option<usize>> = vec![None; caps.len()];
            let mut has = vec![false; parts];
            for &(_, c, p) in &all {
                if want[c].is_none() && !has[part[p]] {
                    (want[c], has[part[p]]) = (Some(p), true);
                }
            }
            for &(_, c, p) in &all {
                want[c].get_or_insert(p);
            }
            let want: Vec<usize> = want.into_iter().flatten().collect();
            assert_eq!(got, want, "{case}");
        }
    }

    /// A rail as a board has it: each capacitor within 3 mm of a pin of its
    /// own. Nearly all get it.
    #[test]
    fn a_rail_of_capacitors_finds_its_own_pins() {
        let mut state = 7u64;
        let mut next = |n: i64| {
            state = (state.wrapping_mul(6_364_136_223_846_793_005)).wrapping_add(1);
            ((state >> 33) as i64).rem_euclid(n)
        };
        let n = 300;
        let pins: Vec<Point> = (0..n)
            .map(|_| Point::new(next(300 * MM), next(300 * MM)))
            .collect();
        let caps: Vec<Point> = (pins.iter())
            .map(|p| Point::new(p.x + next(3 * MM), p.y + next(3 * MM)))
            .collect();
        let part: Vec<usize> = (0..n).collect();
        let mut of = vec![0; n];
        by_place(&caps, &pins, &part, &mut of);
        let own = (0..n).filter(|i| of[*i] == *i).count();
        assert!(own > 280, "{own}");
    }
}
