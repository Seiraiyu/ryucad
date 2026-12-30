//! The rules, by process. Each judges a part's facts against a profile's
//! limits and says how it went; phase 6 adds sheet metal's.

use crate::finding::{Judged, Level, Raw};
use crate::hole::{Hole, Holes, Plain, Thread};
use crate::limit::{Limit, NoLimit, Var, Vars};
use crate::verdict::{Bound, Verdict, judge};
use ryukei::interval::Interval;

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
}

/// A check a process has.
pub struct Rule {
    pub name: &'static str,
    /// The methods it is for; none is every one.
    pub methods: &'static [&'static str],
    pub run: fn(&Holes, &[Entry]) -> Outcome,
}

const CNC: [Rule; 3] = [
    Rule {
        name: "drill_diameter",
        methods: &[],
        run: drill_diameter,
    },
    Rule {
        name: "hole_depth",
        methods: &[],
        run: hole_depth,
    },
    Rule {
        name: "thread_depth",
        methods: &[],
        run: thread_depth,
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
fn drill_diameter(part: &Holes, limits: &[Entry]) -> Outcome {
    each("drill_diameter", part, |h, out| {
        let size = ("diameter", h.diameter);
        place("drill_diameter", h, None, &[size], h.diameter, limits, out);
        true
    })
}

/// The wall's length against the drill's diameter.
fn hole_depth(part: &Holes, limits: &[Entry]) -> Outcome {
    each("hole_depth", part, |h, out| {
        let sizes = [("depth", h.depth), ("diameter", h.diameter)];
        place("hole_depth", h, None, &sizes, h.diameter, limits, out);
        true
    })
}

/// The thread's length, and a blind hole's plain wall below it, against
/// the nominal diameter.
fn thread_depth(part: &Holes, limits: &[Entry]) -> Outcome {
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
            place(RULE, h, Some(what), &sizes, nominal, limits, out);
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
        let n = part.holes.iter().filter(|h| h.thread == of).count();
        if n > 0 {
            out.skipped.push((why, n));
        }
    }
    let lone = part.unsure.iter().filter(|u| !u.whole).count();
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
    part: &Holes,
    mut f: impl FnMut(&Hole, &mut Vec<Raw>) -> bool,
) -> Outcome {
    let mut raws = Vec::new();
    let judged = part.holes.iter().filter(|h| f(h, &mut raws)).count();
    let known = part
        .unsure
        .iter()
        .filter(|u| u.whole || rule != "thread_depth");
    raws.extend(known.map(|u| Raw {
        reason: u.reason.clone(),
        ..blank(rule, &u.features, &u.members, u.at)
    }));
    let recess = "a shallow round pocket with a flat floor isn't a drilled hole";
    let skipped = match part.recesses {
        0 => Vec::new(),
        n => vec![(recess, n)],
    };
    Outcome {
        raws,
        judged,
        skipped,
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
        at,
    }
}

/// One measurement of a hole against each limit there is for it. `sizes`
/// is the one judged, then what else the message shows; `diameter` is the
/// one the limits mean. A place past a shop's least value isn't said to be
/// past its advised one too.
fn place(
    rule: &'static str,
    h: &Hole,
    what: Option<&str>,
    sizes: &[(&'static str, Interval)],
    diameter: Interval,
    limits: &[Entry],
    out: &mut Vec<Raw>,
) {
    let measured = sizes[0].1;
    let vars = Vars::default()
        .with(Var::Diameter, diameter)
        .with(Var::Depth, h.depth);
    let mut own: Vec<Raw> = Vec::new();
    let of = limits
        .iter()
        .enumerate()
        .filter(|(_, l)| what.is_none() || l.what.as_deref() == what);
    for (index, l) in of {
        let mut raw = Raw {
            measured: sizes.to_vec(),
            ..blank(rule, &h.features, &h.members, Some(h.at))
        };
        match l.limit.at(&vars) {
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
            ..blank(rule, &h.features, &h.members, Some(h.at))
        });
    }
    let fault =
        |r: &Raw, level| r.verdict == Verdict::Fault && r.limit.is_some_and(|l| l.level == level);
    if own.iter().any(|r| fault(r, Level::Least)) {
        own.retain(|r| fault(r, Level::Least));
    }
    out.append(&mut own);
}
