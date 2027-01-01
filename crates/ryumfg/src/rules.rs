//! The rules, by process. Each judges a part's facts against a profile's
//! limits and says how it went; phase 6 adds sheet metal's.

use crate::corner::{Access, Corner, Way};
use crate::finding::{Judged, Level, Raw};
use crate::gap::Place;
use crate::hole::{Facts, Hole, Plain, Thread, Unsure};
use crate::limit::{Limit, NoLimit, Var, Vars};
use crate::verdict::{ALLOWANCE, Bound, Verdict, judge};
use ryukei::interval::Interval;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// One limit of a check, as a profile gives it.
#[derive(Clone, Debug)]
pub struct Entry {
    pub limit: Limit,
    pub level: Level,
    pub bound: Bound,
    /// Which of the check's measurements it is for, where there are
    /// several.
    pub what: Option<String>,
}

/// How a rule went over a part.
#[derive(Clone, Debug)]
pub struct Outcome {
    /// Clear ones too: [`fold`](crate::fold) drops them.
    pub raws: Vec<Raw>,
    /// How many places it judged.
    pub judged: usize,
    /// Places it doesn't judge, by why, with how many.
    pub skipped: Vec<(&'static str, usize)>,
    /// Where those are that are worth a look, by why.
    pub places: BTreeMap<&'static str, Vec<Place>>,
}

/// A check a process has.
pub struct Rule {
    pub name: &'static str,
    /// The methods it is for; none is every one.
    pub methods: &'static [&'static str],
    /// A part that says no method can't be held to it: one of its faults
    /// may be sound by another method.
    pub by_method: bool,
    pub run: fn(&Facts, &[Entry]) -> Outcome,
}

const INNER_CORNER: &str = "inner_corner_radius";
const SLOT_WIDTH: &str = "slot_width";

const CNC: [Rule; 5] = [
    Rule {
        name: "drill_diameter",
        methods: &[],
        by_method: false,
        run: drill_diameter,
    },
    Rule {
        name: "hole_depth",
        methods: &[],
        by_method: false,
        run: hole_depth,
    },
    Rule {
        name: "thread_depth",
        methods: &[],
        by_method: false,
        run: thread_depth,
    },
    Rule {
        name: INNER_CORNER,
        methods: &["milled"],
        by_method: true,
        run: inner_corner_radius,
    },
    Rule {
        name: SLOT_WIDTH,
        methods: &["milled"],
        by_method: true,
        run: slot_width,
    },
];

/// The rules of `process`; none when it has none yet.
pub fn rules(process: &str) -> &'static [Rule] {
    match process {
        "cnc" => &CNC,
        _ => &[],
    }
}

impl Rule {
    /// Whether it is for `method`; a part that says none is held to all.
    pub fn applies(&self, method: Option<&str>) -> bool {
        self.methods.is_empty() || method.is_none_or(|m| self.methods.contains(&m))
    }
}

impl Outcome {
    /// The worst of its results; clear when nothing broke a limit.
    pub fn verdict(&self) -> Verdict {
        self.raws
            .iter()
            .map(|r| r.verdict)
            .min()
            .unwrap_or(Verdict::Clear)
    }

    /// Whether there was nothing it is for, only places it doesn't judge.
    pub fn idle(&self) -> bool {
        self.judged == 0 && self.raws.is_empty() && !self.skipped.is_empty()
    }
}

/// The least drill: a tapped hole's is its tap drill.
fn drill_diameter(part: &Facts, limits: &[Entry]) -> Outcome {
    each("drill_diameter", part, |h, out| {
        let size = ("diameter", h.diameter);
        let spot = h.spot(h.diameter);
        place("drill_diameter", &spot, None, &[size], limits, out);
        true
    })
}

/// The wall's length against the drill's diameter.
fn hole_depth(part: &Facts, limits: &[Entry]) -> Outcome {
    each("hole_depth", part, |h, out| {
        let sizes = [("depth", h.depth), ("diameter", h.diameter)];
        place("hole_depth", &h.spot(h.diameter), None, &sizes, limits, out);
        true
    })
}

/// The thread's length, and a blind hole's plain wall below it, against
/// the nominal diameter.
fn thread_depth(part: &Facts, limits: &[Entry]) -> Outcome {
    const RULE: &str = "thread_depth";
    let mut out = each(RULE, part, |h, out| {
        let Thread::Known {
            nominal,
            length,
            plain,
        } = h.thread
        else {
            return false;
        };
        let mut judge = |what: &'static str, x: Interval| {
            let sizes = [(what, x), ("diameter", nominal)];
            place(RULE, &h.spot(nominal), Some(what), &sizes, limits, out);
        };
        judge("length", length);
        match plain {
            Plain::Through => {}
            Plain::Below(x) => judge("plain", x),
            Plain::Unsure => out.push(Raw {
                reason: "whether a tapped hole goes through can't be told".into(),
                ..blank(RULE, &h.features, &h.members, Some(h.at))
            }),
        }
        true
    });
    for (why, of) in [
        (
            "the thread isn't known: no hole feature made it",
            Thread::Unknown,
        ),
        ("taper pipe threads aren't covered", Thread::NotCovered),
    ] {
        let n = part.holes.holes.iter().filter(|h| h.thread == of).count();
        if n > 0 {
            out.skipped.push((why, n));
        }
    }
    let lone = part.holes.unsure.iter().filter(|u| !u.whole).count();
    if lone > 0 {
        let why = "the thread isn't known: the wall may be a hole's or not";
        out.skipped.push((why, lone));
    }
    out
}

/// Each hole through `f`, which says whether it judged it, and then what
/// couldn't be measured: whole solids for every rule, and lone walls for
/// all but the thread's, which counts them.
fn each(
    rule: &'static str,
    part: &Facts,
    mut f: impl FnMut(&Hole, &mut Vec<Raw>) -> bool,
) -> Outcome {
    let part = &part.holes;
    let mut raws = Vec::new();
    let judged = part.holes.iter().filter(|h| f(h, &mut raws)).count();
    let known = part
        .unsure
        .iter()
        .filter(|u| u.whole || rule != "thread_depth");
    raws.extend(known.map(|u| doubt(rule, u)));
    let counted = part.counted.iter();
    let skipped = counted.filter_map(|(p, n)| Some((p.said()?, *n))).collect();
    Outcome {
        raws,
        judged,
        skipped,
        places: BTreeMap::new(),
    }
}

/// A place nothing can be said of, yet to be told why.
fn blank(rule: &'static str, features: &[String], members: &[String], at: Option<[f64; 3]>) -> Raw {
    Raw {
        rule,
        verdict: Verdict::CannotSay,
        reason: String::new(),
        features: features.to_vec(),
        members: members.to_vec(),
        measured: Vec::new(),
        limit: None,
        impossible: false,
        each_side: false,
        at,
    }
}

/// What couldn't be measured, as a result.
fn doubt(rule: &'static str, u: &Unsure) -> Raw {
    Raw {
        reason: u.reason.clone(),
        ..blank(rule, &u.features, &u.members, u.at)
    }
}

/// Each inner corner by the edge that comes closest to letting a tool make
/// it: a tool needs to come along only one of them.
fn inner_corner_radius(part: &Facts, limits: &[Entry]) -> Outcome {
    let mut raws: Vec<Raw> = part
        .corners
        .corners
        .iter()
        .flat_map(|c| corner(c, limits))
        .collect();
    let whole = part.holes.unsure.iter().filter(|u| u.whole);
    let unsure = whole.chain(&part.corners.unsure);
    raws.extend(unsure.map(|u| doubt(INNER_CORNER, u)));
    let counted = part.corners.counted();
    Outcome {
        raws,
        judged: part.corners.corners.len(),
        skipped: counted
            .into_iter()
            .filter_map(|(why, n)| Some((why.said()?, n)))
            .collect(),
        places: BTreeMap::new(),
    }
}

fn corner(c: &Corner, limits: &[Entry]) -> Vec<Raw> {
    let cannot = |w: &Way, why: &str| {
        vec![Raw {
            reason: why.into(),
            measured: vec![("radius", w.radius), ("depth", w.depth)],
            ..blank(INNER_CORNER, &w.features, &w.members, Some(w.at))
        }]
    };
    let mut best: Option<(Vec<Raw>, [f64; 3])> = None;
    for w in &c.ways {
        let own = match w.access {
            Access::Closed => continue,
            Access::Unsure => cannot(w, "whether a tool can come along an edge can't be told"),
            Access::Open => {
                let mut own = Vec::new();
                let spot = Spot {
                    features: &w.features,
                    members: &w.members,
                    at: w.at,
                    doubt: None,
                    vars: Vars::default()
                        .with(Var::Radius, w.radius)
                        .with(Var::Depth, w.depth),
                };
                let sizes = [("radius", w.radius), ("depth", w.depth)];
                place(INNER_CORNER, &spot, None, &sizes, limits, &mut own);
                own.iter_mut().for_each(|r| r.each_side = w.each_side);
                own
            }
        };
        // Of edges as near to sound as each other, the first in space, so
        // the answer doesn't depend on what the edges are named.
        let sooner = |(b, at): &(Vec<Raw>, [f64; 3])| {
            better(&own, b) || !better(b, &own) && before(w.at, *at)
        };
        if best.as_ref().is_none_or(sooner) {
            best = Some((own, w.at));
        }
    }
    if let Some((best, _)) = best {
        return best;
    }
    // The part is in the way along every edge.
    let sooner = c
        .ways
        .iter()
        .reduce(|a, b| if before(b.at, a.at) { b } else { a });
    let Some(first) = sooner else {
        return Vec::new();
    };
    let sharp = c.ways.iter().all(|w| w.radius.hi() <= 0.0);
    if !sharp || c.ways.len() < 3 {
        let why = "the part is in the way of a straight tool along every edge of it";
        return cannot(first, why);
    }
    // A cutter that turns leaves its radius on one of the three.
    let all = |of: fn(&Way) -> &Vec<String>| -> Vec<String> {
        c.ways.iter().flat_map(of).cloned().collect()
    };
    vec![Raw {
        verdict: Verdict::Fault,
        measured: vec![("radius", first.radius)],
        impossible: true,
        ..blank(
            INNER_CORNER,
            &all(|w| &w.features),
            &all(|w| &w.members),
            Some(first.at),
        )
    }]
}

/// Whether one edge's results are nearer to sound than another's.
fn better(a: &[Raw], b: &[Raw]) -> bool {
    // The worst of an edge's results: its verdict, an error before a
    // warning, and how far past the limit.
    let worst = |rs: &[Raw]| {
        let of = |r: &Raw| {
            let level = r.limit.map_or(Level::Advised, |l| l.level);
            (r.verdict, level, -crate::fold::short(r).max(0.0))
        };
        let mut all: Vec<_> = rs.iter().map(of).collect();
        all.sort_by(|x, y| {
            let by = x.0.cmp(&y.0).then(x.1.cmp(&y.1));
            by.then(x.2.total_cmp(&y.2))
        });
        all.first().copied()
    };
    match (worst(a), worst(b)) {
        (Some(x), Some(y)) => match x.0.cmp(&y.0).then(x.1.cmp(&y.1)) {
            // Past the limit by as much is no better.
            Ordering::Equal => x.2 > y.2 + ALLOWANCE,
            by => by.is_gt(),
        },
        _ => false,
    }
}

/// Whether `a` comes before `b` by its coordinates in turn, those that
/// are the same within the resolution aside.
fn before(a: [f64; 3], b: [f64; 3]) -> bool {
    let differs = a.iter().zip(&b).find(|(x, y)| (*x - *y).abs() > ALLOWANCE);
    differs.is_some_and(|(x, y)| x < y)
}

/// Each narrow gap's width.
fn slot_width(part: &Facts, limits: &[Entry]) -> Outcome {
    let mut raws = Vec::new();
    if limits.is_empty() || limits.iter().any(|l| l.limit.at(&Vars::default()).is_err()) {
        raws.push(Raw {
            reason: "the profile gives no one width to look for".into(),
            ..blank(SLOT_WIDTH, &[], &[], None)
        });
    }
    for g in &part.gaps.gaps {
        let spot = Spot {
            features: &g.features,
            members: &g.members,
            at: g.at,
            doubt: None,
            vars: Vars::default(),
        };
        let mut sizes = vec![("width", g.width)];
        // To a tenth, so that alike ones fold.
        let tenth = |x: f64| Interval::point((x * 10.0).round() / 10.0);
        if let Some(d) = g.straight {
            // To a hundredth of a millimetre.
            sizes.push(("straight", Interval::point((d * 1e5).round() / 1e5)));
        }
        if let Some([apart, off]) = g.lean {
            sizes.extend([("apart_deg", tenth(apart)), ("off_deg", tenth(off))]);
        }
        place(SLOT_WIDTH, &spot, None, &sizes, limits, &mut raws);
    }
    let whole = part.holes.unsure.iter().filter(|u| u.whole);
    let unsure = whole.chain(&part.gaps.unsure);
    raws.extend(unsure.map(|u| doubt(SLOT_WIDTH, u)));
    Outcome {
        raws,
        judged: part.gaps.gaps.len(),
        skipped: part.gaps.passed.iter().map(|(w, n)| (*w, *n)).collect(),
        places: part.gaps.places.clone(),
    }
}

/// The widest gap any of `limits` asks about, metres; none when one can't
/// be read without a size.
pub fn widest_slot(limits: &[Entry]) -> Option<f64> {
    let all: Option<Vec<f64>> = limits
        .iter()
        .map(|l| Some(l.limit.at(&Vars::default()).ok()?.hi()))
        .collect();
    all?.into_iter().reduce(f64::max)
}

/// Somewhere that is judged.
struct Spot<'a> {
    features: &'a [String],
    members: &'a [String],
    at: [f64; 3],
    /// Why its bounds are far apart, when they are.
    doubt: Option<&'static str>,
    /// What the limits read.
    vars: Vars,
}

impl Hole {
    /// `diameter` is the one the limits mean.
    fn spot(&self, diameter: Interval) -> Spot<'_> {
        Spot {
            features: &self.features,
            members: &self.members,
            at: self.at,
            doubt: self.doubt,
            vars: Vars::default()
                .with(Var::Diameter, diameter)
                .with(Var::Depth, self.depth),
        }
    }
}

/// One measurement of a place against each limit there is for it. `sizes`
/// is the one judged, then what else the message shows. A place past a shop's least value isn't said to be
/// past its advised one too.
fn place(
    rule: &'static str,
    h: &Spot<'_>,
    what: Option<&str>,
    sizes: &[(&'static str, Interval)],
    limits: &[Entry],
    out: &mut Vec<Raw>,
) {
    let measured = sizes[0].1;
    let mut own: Vec<Raw> = Vec::new();
    let of = limits
        .iter()
        .enumerate()
        .filter(|(_, l)| what.is_none() || l.what.as_deref() == what);
    for (index, l) in of {
        let mut raw = Raw {
            measured: sizes.to_vec(),
            ..blank(rule, h.features, h.members, Some(h.at))
        };
        match l.limit.at(&h.vars) {
            Ok(value) => {
                raw.verdict = judge(measured, value, l.bound);
                raw.limit = Some(Judged {
                    index,
                    level: l.level,
                    bound: l.bound,
                    value,
                });
                if raw.verdict == Verdict::CannotSay {
                    let near = "it is too close to the limit to tell";
                    raw.reason = h.doubt.unwrap_or(near).into();
                }
            }
            Err(NoLimit::NotInTable(_)) => {
                raw.reason = "the profile gives no limit at this size".into();
            }
            Err(NoLimit::Unmeasured(v)) => {
                raw.reason = format!("the limit reads the {}, which isn't measured", v.name());
            }
        }
        own.push(raw);
    }
    if own.is_empty() {
        own.push(Raw {
            reason: "the profile has no limit for it".into(),
            ..blank(rule, h.features, h.members, Some(h.at))
        });
    }
    let fault =
        |r: &Raw, level| r.verdict == Verdict::Fault && r.limit.is_some_and(|l| l.level == level);
    if own.iter().any(|r| fault(r, Level::Least)) {
        own.retain(|r| fault(r, Level::Least));
    }
    out.append(&mut own);
}
