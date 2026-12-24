//! Board lint (ryueda 16.H, design 1360 phase 13): soft findings about a
//! board's quality, each with its points, and the board's score, as the
//! schematic's lint (`ryusch::lint`) scores sheets. The rules run inside
//! DRC's check (so a live edit keeps their findings as it keeps DRC's) and
//! are set apart from DRC's findings there; [`lint`] prices them under the
//! board's preferences, `boards/<b>/lint.json`. DRC holds the hard rules;
//! lint never fails `check` unless a preference makes a rule an error.

use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use ryusch::lint::{Rule, Severity};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The board's lint preferences: `boards/<b>/lint.json`.
pub const FILE: &str = "lint.json";
pub const KIND: &str = "ryueda.board-lint";
pub const FORMAT: u64 = 1;

/// Parts the score's points are spread over, at the least (question 1895).
pub const NORMALISE_PER: u32 = 10;

/// A rule's threshold: its name, default, unit and range.
#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub name: &'static str,
    pub default: i64,
    /// `nm`, `per_mille`, `mdeg`, `count`, `celsius` or `flag`.
    pub unit: &'static str,
    pub min: i64,
    pub max: i64,
    pub what: &'static str,
}

/// A board lint rule: the schematic lint's shape and its thresholds.
#[derive(Clone, Copy, Debug)]
pub struct BoardRule {
    pub rule: Rule,
    pub params: &'static [Param],
}

impl BoardRule {
    pub fn code(&self) -> &'static str {
        self.rule.code
    }

    pub fn param(&self, name: &str) -> Option<&'static Param> {
        self.params.iter().find(|p| p.name == name)
    }
}

const MM: i64 = 1_000_000;

const fn p(
    name: &'static str,
    default: i64,
    unit: &'static str,
    min: i64,
    max: i64,
    what: &'static str,
) -> Param {
    Param {
        name,
        default,
        unit,
        min,
        max,
        what,
    }
}

#[allow(clippy::too_many_arguments)]
const fn r(
    code: &'static str,
    weight: i64,
    unit: &'static str,
    what: &'static str,
    why: &'static str,
    fix: &'static str,
    evidence: &'static str,
    params: &'static [Param],
) -> BoardRule {
    BoardRule {
        rule: Rule {
            code,
            weight,
            unit,
            what,
            why,
            fix,
            evidence,
        },
        params,
    }
}

/// Every board lint rule, its default weight, unit and thresholds. Codes
/// are stable and never reused.
pub const RULES: [BoardRule; 27] = [
    // Placement.
    r(
        "pcb_decap_far",
        5,
        "a capacitor",
        "A decoupling capacitor's loop to the pin it serves (supply half and return half, as PI measures it) is past the lint limit.",
        "A long loop is inductance between the pin and its charge: the capacitor stops decoupling at the frequencies it was placed for.",
        "Move the capacitor beside its pin, with its ground via at its pad.",
        "Design 1360: half PI's 10 mm `pi_decoupling_far` error, so lint warns before PI fails; the loop as ryueda 12.E measures it.",
        &[p(
            "loop_max_nm",
            5 * MM,
            "nm",
            0,
            100 * MM,
            "The longest loop without points.",
        )],
    ),
    r(
        "pcb_idiom_apart",
        3,
        "a part",
        "A schematic idiom's part (a pull resistor, a series termination, a crystal's load capacitor) far from the pad it serves.",
        "The idiom works at its pin: a termination away from its driver, or load capacitors away from their crystal, add the trace they were meant to tame.",
        "Move the part beside the pad it serves.",
        "Design 1360; the schematic's idioms (ryusch::idiom) drawn at their pin, placed at it.",
        &[
            p(
                "reach_nm",
                5 * MM,
                "nm",
                0,
                100 * MM,
                "The farthest a pull or termination stands from its pad.",
            ),
            p(
                "crystal_reach_nm",
                3 * MM,
                "nm",
                0,
                100 * MM,
                "The farthest a crystal's load capacitor stands from the crystal.",
            ),
        ],
    ),
    r(
        "pcb_rotation_mixed",
        2,
        "a part",
        "A passive in a row turned unlike the row's most common rotation.",
        "Rows read and assemble as one: a part turned differently is checked by eye on its own.",
        "Turn it to the row's rotation.",
        "Design 1360; assembly practice (IPC-7351's orientation guidance) keeps like parts alike.",
        &[
            p(
                "row_tolerance_nm",
                MM / 2,
                "nm",
                0,
                10 * MM,
                "How far across its line a part may sit and still be in the row.",
            ),
            p(
                "row_gap_nm",
                5 * MM,
                "nm",
                0,
                50 * MM,
                "The farthest gap along a row.",
            ),
        ],
    ),
    r(
        "pcb_pin1_inconsistent",
        2,
        "a part",
        "A part whose pin 1 or polarity pad lies in another quadrant than most parts of its footprint on its side.",
        "An inspector checks polarity by pattern; a part turned against its kind is the one that gets fitted backwards.",
        "Turn it so its marked pad lies where its kind's do.",
        "Design 1360; IPC-7351's orientation guidance.",
        &[],
    ),
    r(
        "pcb_off_grid",
        1,
        "a part",
        "A placement off the placement grid.",
        "Off-grid parts misalign rows and make edits by hand awkward.",
        "Move it onto the grid (`board place` snaps).",
        "Design 1360; the board's placement grid (rules' placement_grid).",
        &[p(
            "imported",
            0,
            "flag",
            0,
            1,
            "1 judges parts an import placed too.",
        )],
    ),
    r(
        "pcb_out_of_line",
        1,
        "a part",
        "A row's part off the row's line by more than the placement grid.",
        "A row a fraction out of line reads as a mistake.",
        "Move it onto the row's line.",
        "Design 1360.",
        &[],
    ),
    r(
        "pcb_connector_inward",
        5,
        "a connector",
        "A connector away from the board's edge, or with its mating side facing in.",
        "A cable must reach it past other parts, and its mating force bends the board's middle.",
        "Move it to the edge with its mating side out.",
        "Design 1360; enclosure practice.",
        &[p(
            "edge_max_nm",
            2 * MM,
            "nm",
            0,
            50 * MM,
            "The farthest a connector's courtyard stands from the edge.",
        )],
    ),
    r(
        "pcb_crowded",
        1,
        "a cell",
        "A 5 mm cell whose courtyards cover more than the share.",
        "Crowded parts leave no room for rework, probing or routing.",
        "Spread the parts.",
        "Design 1360.",
        &[
            p("cell_nm", 5 * MM, "nm", MM, 50 * MM, "The cells' side."),
            p(
                "share_max",
                600,
                "per_mille",
                0,
                1000,
                "The most of a cell courtyards cover.",
            ),
        ],
    ),
    r(
        "pcb_access_blocked",
        3,
        "a part",
        "Another part's courtyard close to a footprint's access keepout.",
        "A tool, a plug or a finger needs more than the keepout's bare outline.",
        "Move the other part away.",
        "Design 1360; question 2459: the access keepouts (ryueda 16.E) are what a footprint declares.",
        &[p(
            "clear_nm",
            MM,
            "nm",
            0,
            20 * MM,
            "The least gap to an access keepout.",
        )],
    ),
    // Routing.
    r(
        "pcb_detour",
        2,
        "a connection",
        "A routed connection much longer than the straight line between its pads.",
        "A detour adds length, delay and coupling for nothing.",
        "Route it more directly.",
        "Design 1360.",
        &[
            p(
                "ratio_max",
                2000,
                "per_mille",
                1000,
                100_000,
                "The longest routed length, per mille of the direct one.",
            ),
            p(
                "min_nm",
                5 * MM,
                "nm",
                0,
                100 * MM,
                "Shorter connections aren't judged: their detour is a fanout.",
            ),
        ],
    ),
    r(
        "pcb_bends",
        1,
        "a bend",
        "A track run with more turns than the limit.",
        "Every bend is length and a place for acid traps and reflections.",
        "Route it straighter.",
        "Design 1360.",
        &[p(
            "bends_max",
            4,
            "count",
            0,
            100,
            "The most turns a run takes without points.",
        )],
    ),
    r(
        "pcb_jog",
        1,
        "a jog",
        "Two opposite turns joined by a short segment: a dogleg.",
        "A jog is two bends for nothing.",
        "Straighten it.",
        "Design 1360.",
        &[p(
            "jog_max_nm",
            MM / 2,
            "nm",
            0,
            10 * MM,
            "The longest segment that makes a jog.",
        )],
    ),
    r(
        "pcb_right_angle",
        2,
        "a corner",
        "A track turning by a right angle.",
        "Right angles etch unevenly and read as hand routing; 45° corners are the convention.",
        "Chamfer the corner.",
        "Design 1360; common routing practice.",
        &[],
    ),
    r(
        "pcb_offaxis_entry",
        1,
        "an entry",
        "A track entering an SMD pad off its axis where the entry rule allows it.",
        "Off-axis entries pull the part as the solder melts.",
        "Enter the pad along its axis.",
        "Design 1360; IPC-7351's land guidance.",
        &[p(
            "off_max_mdeg",
            0,
            "mdeg",
            0,
            90_000,
            "The largest angle off the pad's axis without points.",
        )],
    ),
    r(
        "pcb_under_part",
        2,
        "a track",
        "A track under a part (DRC's drc_under_part, priced).",
        "Copper under a part can't be reworked or inspected.",
        "Route it around the part.",
        "Design 1360; ryueda 16.E's warning.",
        &[],
    ),
    r(
        "pcb_vias_per_net",
        1,
        "a via",
        "A net with more vias than the limit per connection.",
        "Each via is inductance, a drill and a place to fail.",
        "Route on fewer layers.",
        "Design 1360.",
        &[p(
            "per_connection_max",
            2,
            "count",
            0,
            100,
            "The most vias per connection without points.",
        )],
    ),
    r(
        "pcb_split_crossing",
        5,
        "a track",
        "A track crossing a split in its reference (DRC's drc_reference_split, priced).",
        "Its return current detours round the split: a loop that radiates.",
        "Route it over unbroken reference, or stitch the split.",
        "Design 1360; ryueda 16.C.",
        &[],
    ),
    r(
        "pcb_unreferenced",
        5,
        "a track",
        "A track with no reference plane under it.",
        "Without a plane its return current has no close path.",
        "Pour a plane under it, or route it over one.",
        "Design 1360; ryueda 16.C's drc_reference_void, and outer tracks over bare layers.",
        &[p(
            "run_max_nm",
            10 * MM,
            "nm",
            0,
            500 * MM,
            "The longest run over a bare adjacent layer.",
        )],
    ),
    r(
        "pcb_width_for_current",
        3,
        "a track",
        "A rail's track narrower than IPC-2221's width for the rail's current, with a margin.",
        "A narrow track heats and drops voltage.",
        "Widen it.",
        "Design 1360; IPC-2221; question 2460: PI's rails only.",
        &[
            p(
                "rise_c",
                10,
                "celsius",
                1,
                100,
                "The temperature rise IPC-2221 is read at.",
            ),
            p(
                "margin_per_mille",
                1250,
                "per_mille",
                1000,
                10_000,
                "The margin over IPC-2221's width.",
            ),
        ],
    ),
    // Planes.
    r(
        "pcb_plane_fragmented",
        2,
        "a fragment or neck",
        "A pour whose fill breaks into pieces or narrows to necks.",
        "A broken plane is no plane: its return paths and its heat spread end at the break.",
        "Move what splits it, or join the pieces.",
        "Design 1360.",
        &[p(
            "neck_min_nm",
            MM / 2,
            "nm",
            0,
            10 * MM,
            "The narrowest neck without points.",
        )],
    ),
    r(
        "pcb_swiss_cheese",
        3,
        "a pour",
        "A pour whose voids take a large share of its drawn area.",
        "Anti-pads and clearances eat the plane until it stops being one.",
        "Move vias apart, or into rows with copper between.",
        "Design 1360.",
        &[p(
            "share_max",
            300,
            "per_mille",
            0,
            1000,
            "The most of a pour its voids take.",
        )],
    ),
    r(
        "pcb_copper_imbalance",
        2,
        "a layer pair",
        "Two layers symmetric about the stack's middle with very different copper areas.",
        "Unbalanced copper warps the board in reflow.",
        "Pour the sparser layer, or thin the denser.",
        "Design 1360; fabricators' bow and twist guidance.",
        &[p(
            "ratio_max",
            3000,
            "per_mille",
            1000,
            100_000,
            "The most the larger area may be, per mille of the smaller.",
        )],
    ),
    r(
        "pcb_stitching_sparse",
        2,
        "a via or gap",
        "A fast net's layer change with no ground via near it, or a ground pour's edge unstitched.",
        "The return current must change layers too; an unstitched edge radiates.",
        "Add ground vias.",
        "Design 1360.",
        &[
            p(
                "reach_nm",
                MM,
                "nm",
                0,
                20 * MM,
                "The farthest a ground via stands from a fast net's via.",
            ),
            p(
                "pitch_nm",
                5 * MM,
                "nm",
                MM,
                100 * MM,
                "The longest unstitched run along a ground pour's edge.",
            ),
        ],
    ),
    // Silk and documentation.
    r(
        "pcb_designator_far",
        2,
        "a designator",
        "A designator far from its part's courtyard.",
        "A designator away from its part names the wrong one.",
        "Move it beside its part.",
        "Design 1360.",
        &[p(
            "reach_nm",
            2 * MM,
            "nm",
            0,
            50 * MM,
            "The farthest a designator stands from its courtyard.",
        )],
    ),
    r(
        "pcb_designator_style",
        1,
        "a designator",
        "A designator whose size differs from its side's most common one.",
        "Mixed sizes read as mistakes.",
        "Give it the side's size.",
        "Design 1360.",
        &[],
    ),
    r(
        "pcb_polarity_mark_missing",
        5,
        "a part",
        "A polarised part whose footprint marks no pin 1 or polarity on silk or fab.",
        "Without a mark it can be fitted backwards and inspected as right.",
        "Add a pin 1 or polarity mark to the footprint.",
        "Design 1360; IPC-7351's polarity marking.",
        &[p(
            "reach_nm",
            1_500_000,
            "nm",
            0,
            20 * MM,
            "The farthest a mark stands from its pad.",
        )],
    ),
    r(
        "pcb_board_text_missing",
        3,
        "a text",
        "No board name, or no revision, in silk text.",
        "A board without its name and revision can't be told from its others.",
        "Add the text (`board draw text`).",
        "Design 1360.",
        &[],
    ),
];

/// The rule of `code`.
pub fn rule(code: &str) -> Option<&'static BoardRule> {
    RULES.iter().find(|r| r.code() == code)
}

/// Whether `code` is a board lint code.
pub fn is_lint(code: Code) -> bool {
    code_name(code).is_some_and(|n| rule(&n).is_some())
}

fn code_name(code: Code) -> Option<String> {
    serde_json::to_value(code)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
}

/// Where a parameter's value came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Default,
    File,
}

impl Source {
    pub fn word(self) -> &'static str {
        match self {
            Source::Default => "default",
            Source::File => "lint.json",
        }
    }
}

/// The board's lint preferences (`boards/<b>/lint.json`): weights and
/// severities by rule, thresholds by rule and name, and the score's
/// normaliser.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prefs {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub weights: BTreeMap<String, i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub severity: BTreeMap<String, Severity>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, BTreeMap<String, i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalise_per: Option<u32>,
}

impl Prefs {
    /// A rule's weight: the file's, else the rule's.
    pub fn weight(&self, code: &str) -> (i64, Source) {
        match self.weights.get(code) {
            Some(w) => (*w, Source::File),
            None => (rule(code).map_or(0, |r| r.rule.weight), Source::Default),
        }
    }

    /// A rule's severity: the file's, else a warning.
    pub fn severity(&self, code: &str) -> (Severity, Source) {
        match self.severity.get(code) {
            Some(s) => (*s, Source::File),
            None => (Severity::Warning, Source::Default),
        }
    }

    /// A rule's threshold: the file's, else its default. Panics on a
    /// parameter the rule doesn't have: a rule reads only its own.
    pub fn param(&self, code: &str, name: &str) -> (i64, Source) {
        if let Some(v) = self.params.get(code).and_then(|m| m.get(name)) {
            return (*v, Source::File);
        }
        let p = rule(code)
            .and_then(|r| r.param(name))
            .unwrap_or_else(|| panic!("{code} has no parameter {name}"));
        (p.default, Source::Default)
    }

    /// The parameters of `code` as a finding's details hold them.
    pub fn params_json(&self, code: &str) -> Value {
        let mut m = serde_json::Map::new();
        if let Some(r) = rule(code) {
            for p in r.params {
                let (v, s) = self.param(code, p.name);
                m.insert(p.name.into(), json!({"value": v, "source": s.word()}));
            }
        }
        Value::Object(m)
    }

    pub fn normalise_per(&self) -> u32 {
        self.normalise_per.unwrap_or(NORMALISE_PER)
    }

    /// Whether it holds nothing: the file is then deleted.
    pub fn is_empty(&self) -> bool {
        self.weights.is_empty()
            && self.severity.is_empty()
            && self.params.is_empty()
            && self.normalise_per.is_none()
    }

    /// The params alone, as the live state's rules key hashes them: only
    /// they change what the rules find.
    pub fn params_key(&self) -> String {
        format!("{:?}", self.params)
    }

    /// What's wrong with it: an unknown code or parameter, or a value out
    /// of its range, each an error naming `path`.
    pub fn check(&self, path: &str) -> Vec<Fault> {
        let mut out = Vec::new();
        let bad = |msg: String| Fault::error(Code::InvalidDocument, msg).with("path", path);
        let codes = self
            .weights
            .keys()
            .chain(self.severity.keys())
            .chain(self.params.keys());
        for c in codes {
            if rule(c).is_none() {
                out.push(bad(format!("{c} isn't a board lint rule")));
            }
        }
        for (c, m) in &self.params {
            let Some(r) = rule(c) else { continue };
            for (n, v) in m {
                match r.param(n) {
                    None => out.push(bad(format!(
                        "{c} has no parameter {n}; it has {}",
                        names(r)
                    ))),
                    Some(p) if *v < p.min || *v > p.max => out.push(bad(format!(
                        "{c}.{n} = {v} is out of its range {}..={} {}",
                        p.min, p.max, p.unit
                    ))),
                    Some(_) => {}
                }
            }
        }
        for (c, w) in &self.weights {
            if *w < 0 {
                out.push(bad(format!("{c}'s weight {w} is negative")));
            }
        }
        if self.normalise_per == Some(0) {
            out.push(bad("normalise_per must be at least 1".into()));
        }
        out
    }
}

fn names(r: &BoardRule) -> String {
    if r.params.is_empty() {
        "none".into()
    } else {
        r.params
            .iter()
            .map(|p| p.name)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// `lint.json` read: the preferences, or the error that refuses it. Its
/// checks' faults are the loaded file's.
pub fn read(bytes: &[u8], path: &str) -> Result<Prefs> {
    crate::doc::read::<Prefs>(bytes, path, KIND, FORMAT)
}

/// The board's preferences: its file's, or the defaults when it has none
/// or it doesn't read (its fault is the file's).
pub fn prefs(b: &super::load::BoardFiles) -> Prefs {
    match &b.lint {
        Some(crate::library::Loaded { item: Ok(p), .. }) => p.clone(),
        _ => Prefs::default(),
    }
}

/// The error a request naming an unknown rule gets.
pub fn unknown_rule(code: &str) -> Error {
    Error::new(
        Code::NotFound,
        format!("{code} isn't a board lint rule; `ryueda board lint --explain` lists them"),
    )
    .with("code", code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalogue_is_the_codes() {
        assert_eq!(RULES.len(), 27);
        for r in &RULES {
            let code: Code = serde_json::from_value(json!(r.code())).unwrap_or_else(|e| {
                panic!("{} isn't a code: {e}", r.code());
            });
            assert!(is_lint(code), "{}", r.code());
            assert!(r.rule.weight > 0, "{}", r.code());
            assert!(!r.rule.unit.is_empty() && !r.rule.what.is_empty());
            for p in r.params {
                assert!(
                    p.min <= p.default && p.default <= p.max,
                    "{}.{}",
                    r.code(),
                    p.name
                );
            }
        }
        let mut codes: Vec<_> = RULES.iter().map(|r| r.code()).collect();
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), RULES.len(), "codes are unique");
        assert!(!is_lint(Code::DrcClearance));
    }

    #[test]
    fn prefs_read_their_values_and_defaults() {
        let mut p = Prefs::default();
        assert_eq!(
            p.param("pcb_decap_far", "loop_max_nm"),
            (5_000_000, Source::Default)
        );
        assert_eq!(p.weight("pcb_decap_far"), (5, Source::Default));
        p.params
            .entry("pcb_decap_far".into())
            .or_default()
            .insert("loop_max_nm".into(), 8_000_000);
        p.weights.insert("pcb_decap_far".into(), 9);
        assert_eq!(
            p.param("pcb_decap_far", "loop_max_nm"),
            (8_000_000, Source::File)
        );
        assert_eq!(p.weight("pcb_decap_far"), (9, Source::File));
        assert_eq!(
            p.params_json("pcb_decap_far")["loop_max_nm"],
            json!({"value": 8_000_000, "source": "lint.json"})
        );
        assert!(p.check("b/lint.json").is_empty());
    }

    #[test]
    fn prefs_refuse_unknown_codes_parameters_and_ranges() {
        let p: Prefs = serde_json::from_value(json!({
            "weights": {"pcb_nope": 1},
            "params": {"pcb_decap_far": {"loop_nm": 1}, "pcb_crowded": {"share_max": 1001}},
            "normalise_per": 0,
        }))
        .unwrap();
        let f = p.check("b/lint.json");
        let m: Vec<String> = f.iter().map(|f| f.error.message.clone()).collect();
        assert_eq!(f.len(), 4, "{m:#?}");
        assert!(m[0].contains("pcb_nope"));
        assert!(m.iter().any(|m| m.contains("no parameter loop_nm")));
        assert!(m.iter().any(|m| m.contains("share_max = 1001")));
        assert!(m.iter().any(|m| m.contains("normalise_per")));
        assert!(
            serde_json::from_value::<Prefs>(json!({"weight": {}})).is_err(),
            "unknown fields"
        );
    }

    #[test]
    fn prefs_round_trip() {
        let p: Prefs = serde_json::from_value(json!({
            "weights": {"pcb_jog": 3},
            "severity": {"pcb_jog": "error"},
            "params": {"pcb_jog": {"jog_max_nm": 100000}},
            "normalise_per": 20,
        }))
        .unwrap();
        let back: Prefs = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        assert_eq!(p, back);
        assert_eq!(p.severity("pcb_jog").0, Severity::Error);
        assert_eq!(p.normalise_per(), 20);
        assert!(Prefs::default().is_empty());
    }
}
