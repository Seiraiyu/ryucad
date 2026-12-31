//! The kinds of Altium rule beyond the first eighteen (ryueda 16.J): what
//! each sets, or why it sets nothing. Field names are as the pinned
//! boards write them and as AltiumSharp reads them (`PcbRuleKinds.cs`,
//! `PcbRule.cs`, MIT). A kind neither shows (SMD To Corner, Creepage…)
//! is dropped by its name: its fields are never guessed.

use super::pcb;
use super::records::Props;
use super::units::{self, Rounding};
use crate::board::file::CopperLayer;
use crate::board::rules::{
    CornerRule, CornerStyle, FanoutDirection, FanoutRule, LengthRule, PairRule, ReturnPath,
    RuleSet, SmdNeck, TestpointRequired, TestpointRule, TestpointUnder,
};
use crate::board::topology::{Kind as Topology, TopologyRule};
use std::collections::BTreeMap;

/// What a rule of one of these kinds is to ryueda.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    /// Not one of these kinds.
    Other,
    /// It restricts nothing, or only what ryueda always judges.
    Nothing,
    /// ryueda has no rule for it: the reason, and the field at fault.
    Drop(&'static str, Option<&'static str>),
    /// What it sets at its scope, and the fields it can't.
    Set(Box<RuleSet>, Vec<&'static str>),
    /// Lengths matched to `tolerance`: a pair's halves, and nets and
    /// pairs with each other.
    Matched {
        tolerance_nm: i64,
        halves: bool,
        others: bool,
    },
    /// Parts at most this tall.
    Height(i64),
    Room,
}

fn len(p: &Props, key: &str, r: &mut Rounding) -> Option<i64> {
    p.get(key)
        .and_then(pcb::length)
        .map(|v| units::nm(v, r))
        .filter(|v| *v >= 0)
}

fn set(s: RuleSet, left: Vec<&'static str>) -> Read {
    Read::Set(Box::new(s), left)
}

fn is(p: &Props, key: &str, v: &str) -> bool {
    p.get(key).is_some_and(|x| x.trim().eq_ignore_ascii_case(v))
}

/// Whether the rule applies to everything.
fn everywhere(p: &Props) -> bool {
    ["SCOPE1EXPRESSION", "SCOPE2EXPRESSION"].iter().all(|k| {
        p.get(k)
            .is_none_or(|v| v.trim().eq_ignore_ascii_case("All"))
    })
}

/// The kinds [`read`] knows, in lower case.
#[cfg(test)]
pub const READ: [&str; 22] = [
    "unroutednet",
    "unpouredpolygon",
    "unconnectedpin",
    "silktoboardregionclearance",
    "shortcircuit",
    "netantennae",
    "routingtopology",
    "routingpriority",
    "routinglayers",
    "layerpairs",
    "routingcorners",
    "fanoutcontrol",
    "smdneckdown",
    "length",
    "matchedlengths",
    "returnpath",
    "height",
    "fabricationtestpoint",
    "assemblytestpoint",
    "fabricationtestpointusage",
    "assemblytestpointusage",
    "roomdefinition",
];

/// Reads `p`, a rule of `kind`. `layers` is each Altium copper layer's
/// ryueda layer; `pairs` the board's drill layer pairs.
pub fn read(
    kind: &str,
    p: &Props,
    layers: &BTreeMap<u8, CopperLayer>,
    pairs: &[[String; 2]],
    r: &mut Rounding,
) -> Read {
    match kind.to_ascii_lowercase().as_str() {
        // Judged of every board, whatever a rule says.
        "unroutednet" | "unpouredpolygon" | "unconnectedpin" | "silktoboardregionclearance" => {
            Read::Nothing
        }
        "shortcircuit" if p.yes("ALLOWED") => Read::Drop("constraint", Some("ALLOWED")),
        "shortcircuit" => Read::Nothing,
        "netantennae" => match len(p, "NETANTENNAETOLERANCE", r) {
            Some(t) if t > 0 => Read::Drop("constraint", Some("NETANTENNAETOLERANCE")),
            _ if !everywhere(p) => Read::Drop("scope", None),
            _ => Read::Nothing,
        },
        "routingtopology" => {
            let t = p.get("TOPOLOGY").unwrap_or("Shortest").to_ascii_lowercase();
            let kind = if t.contains("shortest") {
                return Read::Nothing;
            } else if t.contains("daisy") && t.contains("mid") {
                Topology::DaisyMidDriven
            } else if t.contains("daisy") && t.contains("simple") {
                Topology::DaisyChain
            } else if t.contains("star") {
                Topology::Star
            } else {
                return Read::Drop("constraint", Some("TOPOLOGY"));
            };
            set(
                RuleSet {
                    topology: Some(TopologyRule {
                        kind,
                        schedule: None,
                    }),
                    ..RuleSet::default()
                },
                Vec::new(),
            )
        }
        // 0 to 100, the higher routed first, as ryueda's.
        "routingpriority" => match u32::try_from(p.int("ROUTINGPRIORITY")) {
            Ok(0) => Read::Nothing,
            Ok(v) => set(
                RuleSet {
                    routing_priority: Some(v),
                    ..RuleSet::default()
                },
                Vec::new(),
            ),
            Err(_) => Read::Drop("constraint", Some("ROUTINGPRIORITY")),
        },
        "routinglayers" => routing_layers(p, layers),
        "layerpairs" => {
            if !p.yes("ENFORCE") {
                return Read::Nothing;
            }
            if pairs.is_empty() {
                return Read::Drop("constraint", Some("ENFORCE"));
            }
            set(
                RuleSet {
                    layer_pairs: Some(pairs.to_vec()),
                    ..RuleSet::default()
                },
                Vec::new(),
            )
        }
        "routingcorners" => corners(p, r),
        "fanoutcontrol" => fanout(p),
        "smdneckdown" => match p.get("PERCENT").and_then(pcb::real) {
            Some(v) if v > 0.0 && v <= 100.0 => set(
                RuleSet {
                    smd_neck: Some(SmdNeck {
                        // Percent to millionths, whole.
                        width_max_ppm: (v * 10_000.0).round() as i64,
                    }),
                    ..RuleSet::default()
                },
                Vec::new(),
            ),
            _ => Read::Drop("constraint", Some("PERCENT")),
        },
        "length" => {
            let (min, max) = (len(p, "MINLIMIT", r), len(p, "MAXLIMIT", r));
            set(
                RuleSet {
                    length: Some(LengthRule {
                        min_nm: min.filter(|v| *v > 0),
                        max_nm: max,
                        ..LengthRule::default()
                    }),
                    ..RuleSet::default()
                },
                Vec::new(),
            )
        }
        "matchedlengths" => {
            if p.yes("USEDELAYUNITS") {
                return Read::Drop("constraint", Some("DELAYTOLERANCE"));
            }
            let Some(tolerance_nm) = len(p, "TOLERANCE", r) else {
                return Read::Drop("constraint", Some("TOLERANCE"));
            };
            let (halves, others) = (
                p.yes("CHECKNETSINDIFFPAIR"),
                p.yes("CHECKDIFFPAIRVSDIFFPAIR") || p.yes("CHECKOTHERS"),
            );
            if !halves && !others {
                return Read::Drop("constraint", Some("CHECKXSIGNALS"));
            }
            Read::Matched {
                tolerance_nm,
                halves,
                others,
            }
        }
        "returnpath" => set(
            RuleSet {
                return_path: Some(ReturnPath::Error),
                ..RuleSet::default()
            },
            // Copper of the reference beyond the track's edge.
            if len(p, "_GAPLIMIT", r).is_some_and(|v| v > 0) {
                vec!["_GAPLIMIT"]
            } else {
                Vec::new()
            },
        ),
        "height" => {
            let mil = 25_400;
            let (min, max) = (len(p, "MINHEIGHT", r).unwrap_or(0), len(p, "MAXHEIGHT", r));
            match max {
                // As Altium makes the rule: 1,000 mil everywhere.
                Some(m) if m == 1_000 * mil && min == 0 && everywhere(p) => {
                    Read::Drop("unused_default", None)
                }
                Some(m) if min == 0 => Read::Height(m),
                _ => Read::Drop("constraint", Some("MINHEIGHT")),
            }
        }
        "fabricationtestpoint" | "assemblytestpoint" => testpoint(p, r),
        "fabricationtestpointusage" | "assemblytestpointusage" => {
            // As Altium makes it: a test point required on every net,
            // which none of its boards means.
            if everywhere(p) {
                return Read::Drop("unused_default", None);
            }
            if p.int("VALID") != 0 {
                return Read::Drop("constraint", Some("VALID"));
            }
            set(
                RuleSet {
                    testpoint_required: Some(TestpointRequired::One),
                    testpoint_max: (!p.yes("ALLOWMULTIPLE")).then_some(1),
                    ..RuleSet::default()
                },
                Vec::new(),
            )
        }
        "roomdefinition" if is(p, "CONFINEMENTSTYLE", "ConfineOut") => {
            Read::Drop("constraint", Some("CONFINEMENTSTYLE"))
        }
        "roomdefinition" => Read::Room,
        _ => Read::Other,
    }
}

/// `TOP LAYER_V5=TRUE|MID LAYER 1_V5=FALSE…`: the board's layers left on,
/// or nothing when all are.
fn routing_layers(p: &Props, layers: &BTreeMap<u8, CopperLayer>) -> Read {
    let mut on: Vec<(u8, String)> = Vec::new();
    let mut off = false;
    for (k, v) in &p.0 {
        let Some(name) = k.strip_suffix("_V5") else {
            continue;
        };
        let Some((id, l)) = layer_id(name).and_then(|id| Some((id, layers.get(&id)?))) else {
            continue;
        };
        if v.trim().eq_ignore_ascii_case("TRUE") {
            on.push((id, l.short()));
        } else {
            off = true;
        }
    }
    if !off {
        return Read::Nothing;
    }
    if on.is_empty() {
        return Read::Drop("constraint", Some("_V5"));
    }
    on.sort_by_key(|(id, _)| layers.values().position(|l| Some(l) == layers.get(id)));
    let mut names: Vec<String> = on.into_iter().map(|(_, l)| l).collect();
    names.dedup();
    set(
        RuleSet {
            layers_allowed: Some(names),
            ..RuleSet::default()
        },
        Vec::new(),
    )
}

/// An Altium copper layer by any of the names its rules and queries use
/// (`TopLayer`, `Mid Layer 3`, `Mid-Layer 3`, `MID3`, `Internal Plane 1`),
/// as its u8 id.
pub fn layer_id(name: &str) -> Option<u8> {
    let n: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let n = n
        .replacen("LAYER", "", 1)
        .replacen("INTERNALPLANE", "PLANE", 1);
    super::board::layer_named(&n)
}

fn corners(p: &Props, r: &mut Rounding) -> Read {
    let style = match p
        .get("CORNERSTYLE")
        .unwrap_or("45-Degree")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "45-degree" | "45 degree" | "45 degrees" => CornerStyle::Deg45,
        "90-degree" | "90 degree" | "90 degrees" => CornerStyle::Deg90,
        "round" | "rounded" => CornerStyle::Arc,
        _ => return Read::Drop("constraint", Some("CORNERSTYLE")),
    };
    // The setback is the autorouter's chamfer, never judged by Altium's
    // DRC: named, not made a rule every short chamfer breaks.
    let left = if ["MINSETBACK", "MAXSETBACK"]
        .iter()
        .any(|k| len(p, k, r).is_some_and(|v| v > 0))
    {
        vec!["MINSETBACK"]
    } else {
        Vec::new()
    };
    set(
        RuleSet {
            corners: Some(CornerRule {
                style,
                setback_min_nm: None,
                radius_min_nm: None,
            }),
            ..RuleSet::default()
        },
        left,
    )
}

fn fanout(p: &Props) -> Read {
    let direction = match p
        .get("FANOUTDIRECTION")
        .map(|v| v.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("inonly") => Some(FanoutDirection::In),
        Some("outonly") => Some(FanoutDirection::Out),
        _ => None,
    };
    let auto = p.get("FANOUTSTYLE").is_none() || is(p, "FANOUTSTYLE", "Auto");
    match (direction, auto) {
        (None, true) => Read::Nothing,
        (None, false) => Read::Drop("constraint", Some("FANOUTSTYLE")),
        (Some(d), auto) => set(
            RuleSet {
                fanout: Some(FanoutRule {
                    direction: Some(d),
                    ..FanoutRule::default()
                }),
                ..RuleSet::default()
            },
            if auto {
                Vec::new()
            } else {
                vec!["FANOUTSTYLE"]
            },
        ),
    }
}

/// A test point's style. As Altium makes the rule (40 to 100 mil, a 1 mil
/// grid, everywhere) it is no wish of the board's.
fn testpoint(p: &Props, r: &mut Rounding) -> Read {
    use crate::board::file::PlacementSide;
    let mil = 25_400;
    let (min, max) = (len(p, "MINSIZE", r), len(p, "MAXSIZE", r));
    let grid = len(p, "TESTPOINTGRID", r).filter(|g| *g > 0 && p.yes("USEGRID"));
    if everywhere(p)
        && min == Some(40 * mil)
        && max == Some(100 * mil)
        && grid.is_none_or(|g| g == mil)
    {
        return Read::Drop("unused_default", None);
    }
    let sides: Vec<PlacementSide> = [
        ("ALLOWSIDETOP", PlacementSide::Top),
        ("ALLOWSIDEBOTTOM", PlacementSide::Bottom),
    ]
    .into_iter()
    .filter(|(k, _)| p.yes(k))
    .map(|(_, s)| s)
    .collect();
    set(
        RuleSet {
            testpoint: Some(TestpointRule {
                size_min_nm: min.filter(|v| *v > 0),
                sides: (sides.len() == 1).then_some(sides),
                under_part: p
                    .get("TESTPOINTUNDERCOMPONENT")
                    .is_some_and(|v| v.eq_ignore_ascii_case("FALSE"))
                    .then_some(TestpointUnder::Forbid),
                grid_nm: grid,
                ..TestpointRule::default()
            }),
            ..RuleSet::default()
        },
        if max.is_some_and(|v| v > 0) {
            vec!["MAXSIZE"]
        } else {
            Vec::new()
        },
    )
}

/// A pair's halves matched to `tolerance_nm`.
pub fn halves(tolerance_nm: i64) -> RuleSet {
    RuleSet {
        pair: Some(PairRule {
            skew_max_nm: Some(tolerance_nm),
            ..PairRule::default()
        }),
        ..RuleSet::default()
    }
}

/// The board's drill layer pairs (`LAYERPAIR0LOW=TOP|LAYERPAIR0HIGH=
/// BOTTOM`), by ryueda's layers, those of copper the board has.
pub fn drill_pairs(board: &Props, layers: &BTreeMap<u8, CopperLayer>) -> Vec<[String; 2]> {
    let mut out: Vec<[String; 2]> = Vec::new();
    for i in 0..64 {
        let of = |end: &str| {
            let id = layer_id(board.get(&format!("LAYERPAIR{i}{end}"))?)?;
            Some((id, *layers.get(&id)?))
        };
        if let (Some(a), Some(b)) = (of("LOW"), of("HIGH")) {
            let pair = [a.1.short(), b.1.short()];
            if pair[0] != pair[1] && !out.contains(&pair) {
                out.push(pair);
            }
        }
    }
    out
}

/// A clearance rule's matrix (`ClearanceObj_Track-ClearanceObj_Via:59055;…`,
/// raw units) as `clearance_by`, entries equal to `gap_nm` left out, the
/// larger where two of Altium's kinds are one of ryueda's, with the most a
/// hole asks of copper and the kinds ryueda has no word for.
pub fn matrix(
    text: &str,
    gap_nm: i64,
    r: &mut Rounding,
) -> (BTreeMap<String, i64>, Option<i64>, Vec<String>) {
    let mut by: BTreeMap<String, i64> = BTreeMap::new();
    let mut hole = None;
    let mut unsaid = Vec::new();
    let word = |k: &str| match k {
        "track" | "arc" => Some("track"),
        "smdpad" => Some("smd_pad"),
        "thpad" => Some("th_pad"),
        "via" => Some("via"),
        "poly" | "region" | "fill" => Some("pour"),
        "text" => Some("graphic"),
        "hole" => Some("hole"),
        _ => None,
    };
    for e in text.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let parsed = e.rsplit_once(':').and_then(|(pair, v)| {
            let (a, b) = pair.split_once('-')?;
            let k = |s: &str| {
                s.trim()
                    .to_ascii_lowercase()
                    .trim_start_matches("clearanceobj_")
                    .to_owned()
            };
            Some((k(a), k(b), v.trim().parse::<i64>().ok()?))
        });
        let Some((a, b, raw)) = parsed else {
            unsaid.push(e.to_owned());
            continue;
        };
        let nm = units::nm(raw, r).max(0);
        match (word(&a), word(&b)) {
            (Some("hole"), Some("hole")) => unsaid.push(e.to_owned()),
            (Some("hole"), Some(_)) | (Some(_), Some("hole")) => {
                hole = Some(hole.unwrap_or(0).max(nm));
            }
            (Some(x), Some(y)) => {
                let key = if x <= y {
                    format!("{x}/{y}")
                } else {
                    format!("{y}/{x}")
                };
                let held = by.entry(key).or_insert(nm);
                *held = (*held).max(nm);
            }
            _ => unsaid.push(e.to_owned()),
        }
    }
    by.retain(|_, v| *v != gap_nm);
    (by, hole.filter(|v| *v > 0), unsaid)
}
