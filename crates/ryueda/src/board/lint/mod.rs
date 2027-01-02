//! Board lint (ryueda 16.H, design 1360 phase 13): soft findings about a
//! board's quality, each with its points, and the board's score, as the
//! schematic's lint (`ryusch::lint`) scores sheets. The rules run inside
//! DRC's check (so a live edit keeps their findings as it keeps DRC's) and
//! are set apart from DRC's findings there; [`lint`] prices them under the
//! board's preferences, `boards/<b>/lint.json`. DRC holds the hard rules;
//! lint never fails `check` unless a preference makes a rule an error.

pub mod cmd;
pub(crate) mod currents;
pub(crate) mod placement;
pub(crate) mod planes;
pub(crate) mod read;
pub(crate) mod reference;
pub(crate) mod routing;
pub(crate) mod rows;
pub mod scoped;
pub(crate) mod silk;
pub(crate) mod space;

use super::drc::{BoardCheck, Finding};
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::rulelang::Effective;
use ryusch::lint::{Rule, Severity};
pub use scoped::{Layer, Lints, ScopedPref, Subject};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The board's lint preferences: `boards/<b>/lint.json`.
pub const FILE: &str = "lint.json";
pub const KIND: &str = "ryueda.board-lint";
/// The newest format read; a file is written in 2 only when it holds what
/// 1 couldn't ([`needs_2`]).
pub const FORMAT: u64 = 2;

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
    /// What of the rule's subjects it may be scoped by (ryueda 16.I).
    pub of: Of,
}

/// What a threshold's scope is matched against (ryueda 16.I).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    /// Its rule's subject.
    Rule,
    /// One of its rule's subjects only.
    Only(Subject),
    /// The whole board: it can't be scoped.
    Board,
}

/// A board lint rule: the schematic lint's shape and its thresholds.
#[derive(Clone, Copy, Debug)]
pub struct BoardRule {
    pub rule: Rule,
    pub params: &'static [Param],
    /// What each of its findings is about, which a scope is matched
    /// against (ryueda 16.I); none for a rule about the whole board.
    pub of: &'static [Subject],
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
        of: Of::Rule,
    }
}

/// `p` scoped by `of` alone, or not at all.
const fn by(p: Param, of: Of) -> Param {
    Param { of, ..p }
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
    of: &'static [Subject],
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
        of,
    }
}

/// Every board lint rule, its default weight, unit and thresholds. Codes
/// are stable and never reused.
pub const RULES: [BoardRule; 28] = [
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
        &[Subject::Part],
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
        &[Subject::Part],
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
            by(
                p(
                    "row_tolerance_nm",
                    MM / 2,
                    "nm",
                    0,
                    10 * MM,
                    "How far across its line a part may sit and still be in the row.",
                ),
                Of::Board,
            ),
            by(
                p(
                    "row_gap_nm",
                    5 * MM,
                    "nm",
                    0,
                    50 * MM,
                    "The farthest gap along a row.",
                ),
                Of::Board,
            ),
        ],
        &[Subject::Part],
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
        &[Subject::Part],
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
        &[Subject::Part],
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
        &[Subject::Part],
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
        &[Subject::Part],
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
            by(
                p("cell_nm", 5 * MM, "nm", MM, 50 * MM, "The cells' side."),
                Of::Board,
            ),
            by(
                p(
                    "share_max",
                    600,
                    "per_mille",
                    0,
                    1000,
                    "The most of a cell courtyards cover.",
                ),
                Of::Board,
            ),
        ],
        &[],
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
        &[Subject::Part],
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
        &[Subject::Net],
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
        &[Subject::Net],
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
        &[Subject::Net],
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
        &[Subject::Net],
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
        &[Subject::Pad],
    ),
    r(
        "pcb_via_near_pad",
        2,
        "a via",
        "A via near a surface pad of its own net, where DRC's rules let it be.",
        "With little mask between them, solder can run from the pad into the via and leave the joint short.",
        "Move the via away (`board fanout` keeps this distance where there is room).",
        "#1564: the 0.25 mm the issue counts a via near by, not a fabricator's limit; DRC holds the preset's own (the mask bridge).",
        &[p(
            "gap_min_nm",
            MM / 4,
            "nm",
            0,
            10 * MM,
            "The least copper to copper gap without points; `board fanout` keeps it where there is room.",
        )],
        &[Subject::Pad],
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
        &[Subject::Part],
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
        &[Subject::Net],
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
        &[Subject::Track],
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
        &[Subject::Net],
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
        &[Subject::Track],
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
        &[Subject::Pour],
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
        &[Subject::Pour],
    ),
    r(
        "pcb_copper_imbalance",
        2,
        "a layer pair",
        "Two layers symmetric about the stack's middle with very different copper areas.",
        "Unbalanced copper warps the board in reflow.",
        "Pour the sparser layer, or thin the denser.",
        "Design 1360; fabricators' bow and twist guidance.",
        &[by(
            p(
                "ratio_max",
                3000,
                "per_mille",
                1000,
                100_000,
                "The most the larger area may be, per mille of the smaller.",
            ),
            Of::Board,
        )],
        &[],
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
            by(
                p(
                    "reach_nm",
                    MM,
                    "nm",
                    0,
                    20 * MM,
                    "The farthest a ground via stands from a fast net's via.",
                ),
                Of::Only(Subject::Via),
            ),
            by(
                p(
                    "pitch_nm",
                    5 * MM,
                    "nm",
                    MM,
                    100 * MM,
                    "The longest unstitched run along a ground pour's edge.",
                ),
                Of::Only(Subject::Pour),
            ),
        ],
        &[Subject::Via, Subject::Pour],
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
        &[Subject::Part],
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
        &[Subject::Part],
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
        &[Subject::Part],
    ),
    r(
        "pcb_board_text_missing",
        3,
        "a text",
        "No board name, or no revision, in silk text.",
        "A board without its name and revision can't be told from its others.",
        "Add the text (`board text add`).",
        "Design 1360.",
        &[],
        &[],
    ),
];

/// The rule of `code`.
pub fn rule(code: &str) -> Option<&'static BoardRule> {
    RULES.iter().find(|r| r.code() == code)
}

/// The rules' codes, in [`RULES`]' order.
pub const CODES: [Code; 28] = [
    Code::PcbDecapFar,
    Code::PcbIdiomApart,
    Code::PcbRotationMixed,
    Code::PcbPin1Inconsistent,
    Code::PcbOffGrid,
    Code::PcbOutOfLine,
    Code::PcbConnectorInward,
    Code::PcbCrowded,
    Code::PcbAccessBlocked,
    Code::PcbDetour,
    Code::PcbBends,
    Code::PcbJog,
    Code::PcbRightAngle,
    Code::PcbOffaxisEntry,
    Code::PcbViaNearPad,
    Code::PcbUnderPart,
    Code::PcbViasPerNet,
    Code::PcbSplitCrossing,
    Code::PcbUnreferenced,
    Code::PcbWidthForCurrent,
    Code::PcbPlaneFragmented,
    Code::PcbSwissCheese,
    Code::PcbCopperImbalance,
    Code::PcbStitchingSparse,
    Code::PcbDesignatorFar,
    Code::PcbDesignatorStyle,
    Code::PcbPolarityMarkMissing,
    Code::PcbBoardTextMissing,
];

/// The rule named `code`'s code.
pub(crate) fn code_of(code: &str) -> Option<Code> {
    (RULES.iter().zip(CODES))
        .find(|(r, _)| r.code() == code)
        .map(|(_, c)| c)
}

/// Whether `code` is a board lint code.
pub fn is_lint(code: Code) -> bool {
    CODES.contains(&code) || code == Code::LintRule
}

/// The findings of the organisation's, the libraries' and the project's
/// own rules (ryueda 16.I). After an edit, those on what it changed, and
/// every finding of a rule it changed what is measured to of; the rest
/// stand ([`UserKept`]).
pub(crate) fn user(c: &super::drc::Ctx) -> Vec<Finding> {
    user_of(c, c.scope)
}

/// [`user`]'s findings judged whole, whatever the edit: what a debug build
/// holds every kept answer to.
#[cfg(debug_assertions)]
pub(crate) fn user_whole(c: &super::drc::Ctx) -> Vec<Finding> {
    user_of(c, super::drc::Scope::All)
}

fn user_of<'a>(c: &super::drc::Ctx<'a>, scope: super::drc::Scope<'a>) -> Vec<Finding> {
    let rules: Vec<&Effective> = c.lint.rules().iter().collect();
    let b = crate::rulelang::board::Board {
        id: c.board,
        files: c.files,
        occs: c.occs,
        shapes: c.shapes,
        conn: c.conn,
        rules: c.rules,
        stackup: &c.stackup,
        subjects: &c.subjects,
    };
    let edit = match scope {
        super::drc::Scope::Dirty(d) if !rules.is_empty() => {
            Some(crate::rulelang::board::Edited::new(&b, d))
        }
        _ => None,
    };
    let (found, stands) = judged(&b, &rules, edit.as_ref());
    if let Some(edit) = edit {
        let by = rules.iter().map(|e| e.full.clone()).zip(stands).collect();
        let _ = c.user.set(UserKept { edit, by });
    }
    found
}

/// Which of the user rules' last findings an edit leaves standing (ryueda
/// 16.I), as [`user`] decided it.
pub(crate) struct UserKept<'a> {
    edit: crate::rulelang::board::Edited<'a>,
    by: BTreeMap<String, crate::rulelang::board::Stands>,
}

impl UserKept<'_> {
    pub(crate) fn keeps(&self, board: &str, f: &Finding) -> bool {
        use crate::rulelang::board::Stands;
        match f.details["rule"].as_str().and_then(|r| self.by.get(r)) {
            Some(Stands::All) => true,
            Some(Stands::Rest) => {
                // One on the rule itself is said again.
                (f.refs.first()).is_some_and(|r| !self.edit.changed(board, r))
            }
            Some(Stands::None) | None => false,
        }
    }
}

/// The lint points of a board as checked, a person's own rules' among them
/// (ryueda 16.I): what choosing between two like places asks. Fewer is
/// better.
pub(crate) struct Points {
    lints: Lints,
    mine: Vec<Effective>,
}

impl Points {
    pub(crate) fn of(p: &crate::project::Project, b: &super::load::BoardFiles) -> Points {
        let all = crate::rulelang::cache::layers(p, crate::rulelang::layers::personal().as_ref());
        Points {
            lints: prefs(p, b),
            mine: (all.rules.iter())
                .filter(|e| e.board() && e.layer == crate::rulelang::Layer::Person)
                .cloned()
                .collect(),
        }
    }

    pub(crate) fn on(
        &self,
        p: &crate::project::Project,
        b: &super::load::BoardFiles,
        c: &BoardCheck,
    ) -> Result<i64> {
        let mine = asked(p, b, c, &self.mine.iter().collect::<Vec<_>>())?;
        let own: i64 = mine
            .iter()
            .filter_map(|f| f.details["points"].as_i64())
            .sum();
        Ok(Sums::of(c, &self.lints).score.points + own)
    }
}

/// `rules`' findings on a board already checked: a person's, one tried
/// before it is written (ryueda 16.I). Never in the check, so its answer
/// is the same whoever asks.
pub(crate) fn asked(
    p: &crate::project::Project,
    b: &super::load::BoardFiles,
    c: &BoardCheck,
    rules: &[&Effective],
) -> Result<Vec<Finding>> {
    if rules.is_empty() {
        return Ok(Vec::new());
    }
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    let (_, occs) = super::occ::occurrences(p, &file.design)?;
    let board = b.id.to_string();
    // The check holds only what its own rules' scopes ask.
    let (pour, style) = scoped::asks_of(rules.iter().copied());
    let mut own = std::borrow::Cow::Borrowed(&c.rules);
    if (pour && !c.rules.facts.asks_in_pour) || (style && !c.rules.facts.asks_via_style) {
        let r = own.to_mut();
        r.lint_asks = (r.lint_asks.0 || pour, r.lint_asks.1 || style);
        r.facts = std::sync::Arc::new(super::facts::of(r, &c.shapes, &board));
    }
    let subjects = scoped::Subjects::new(&own, &c.shapes, &board);
    let (mut out, _) = judged(
        &crate::rulelang::board::Board {
            id: &board,
            files: b,
            occs: &occs,
            shapes: &c.shapes,
            conn: &c.conn,
            rules: &own,
            stackup: &super::stackup::of(&p.presets, file),
            subjects: &subjects,
        },
        rules,
        None,
    );
    for f in &mut out {
        let e = rules.iter().find(|e| f.details["rule"] == e.full.as_str());
        let e = e.expect("a finding is one of the rules'");
        let severity = match e.severity {
            crate::rulelang::rule::Severity::Error => Severity::Error,
            _ => Severity::Warning,
        };
        *f = at_price(f.clone(), e.weight, severity);
    }
    Ok(out)
}

/// `rules`' findings on a board. An ID is of the rule and what it is
/// about, so two rules' findings of one part are two.
fn judged(
    b: &crate::rulelang::board::Board,
    rules: &[&Effective],
    edit: Option<&crate::rulelang::board::Edited>,
) -> (Vec<Finding>, Vec<crate::rulelang::board::Stands>) {
    let (hits, stands) = crate::rulelang::board::judge(b, rules, edit);
    let found = (hits.into_iter())
        .map(|(k, h)| {
            let e = rules[k];
            let what = &e.rule.what;
            let message = match &h.on {
                Some(r) => format!(
                    "{what}: {} {}",
                    r.split_once(':').map_or(r.as_str(), |x| x.1),
                    h.said
                ),
                None => format!("{what}: {}", h.said),
            };
            let mut d = json!({
                "lint": true,
                "units": 1,
                "measured": h.measured,
                "limit": h.limit,
                "unit": h.unit,
                "code": format!("user_{}", e.rule.id),
                "rule": e.full,
                "layer": e.layer.name(),
            });
            if h.least {
                d["least"] = json!(true);
            }
            if let (Some(m), Value::Object(x)) = (d.as_object_mut(), h.more) {
                m.extend(x);
            }
            let refs: Vec<String> = h.on.into_iter().collect();
            let mut of = refs.clone();
            of.push(format!("rule:{}", e.full));
            let mut f = super::drc::finding(
                Code::LintRule,
                crate::fault::Severity::Warning,
                b.id,
                refs,
                message,
                d,
            );
            f.id = super::drc::finding_id(Code::LintRule, b.id, &of);
            f
        })
        .collect();
    (found, stands)
}

/// The name a finding goes by: its code's, or a user rule's
/// `user_<id>`.
pub fn called(f: &Finding) -> String {
    match (f.code, f.details["code"].as_str()) {
        (Code::LintRule, Some(c)) => c.to_owned(),
        _ => name(f.code),
    }
}

/// The code's name, as files write it.
pub fn name(code: Code) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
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
    /// Preferences by scope (ryueda 16.I), by ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub scoped: BTreeMap<crate::id::Id, ScopedPref>,
    /// The rules whose findings are DRC errors too (ryueda 16.I): a
    /// project's or an organisation's to say.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub mandatory: BTreeSet<String>,
}

impl Prefs {
    pub const EMPTY: Prefs = Prefs {
        weights: BTreeMap::new(),
        severity: BTreeMap::new(),
        params: BTreeMap::new(),
        normalise_per: None,
        scoped: BTreeMap::new(),
        mandatory: BTreeSet::new(),
    };

    /// Whether it holds nothing: the file is then deleted.
    pub fn is_empty(&self) -> bool {
        self.weights.is_empty()
            && self.severity.is_empty()
            && self.params.is_empty()
            && self.normalise_per.is_none()
            && self.scoped.is_empty()
            && self.mandatory.is_empty()
    }

    /// What's wrong with it: an unknown code or parameter, or a value out
    /// of its range, each an error naming `path`.
    pub fn check(&self, path: &str) -> Vec<Fault> {
        self.check_in(scoped::Layer::Board, path, "")
    }

    /// [`Prefs::check`] of a layer's, which stand at `at` in their file.
    pub fn check_in(&self, layer: scoped::Layer, path: &str, at: &str) -> Vec<Fault> {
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
        out.extend((scoped::faults(self, layer, at).into_iter()).map(|f| f.with("path", path)));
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

/// Whether preferences hold what format 1 has no words for (ryueda 16.I).
pub fn needs_2(v: &Value) -> bool {
    ["scoped", "mandatory"].iter().any(|k| v.get(k).is_some())
}

/// The preferences board `b` is linted under: its own, its project's and
/// its organisation's.
pub fn prefs(p: &crate::project::Project, b: &super::load::BoardFiles) -> Lints {
    Lints::of(p, b)
}

/// A finding of rule `code` (`board::lint`'s rules make theirs here):
/// its common details (`lint`, `units`, `measured`, `limit`, `unit`,
/// `params`) and `extra`, the rule's own. Its points and severity are
/// [`lint`]'s, under the board's preferences.
#[allow(clippy::too_many_arguments)]
pub(crate) fn found(
    c: &super::drc::Ctx,
    code: Code,
    refs: Vec<String>,
    message: String,
    units: i64,
    measured: i64,
    limit: i64,
    unit: &str,
    extra: Value,
) -> Finding {
    let n = name(code);
    let mut d = json!({
        "lint": true,
        "units": units.max(1),
        "measured": measured,
        "limit": limit,
        "unit": unit,
        "params": c.lint.params_json(&n, None),
    });
    if let (Some(m), Value::Object(x)) = (d.as_object_mut(), extra) {
        m.extend(x);
    }
    let mut f = super::drc::finding(
        code,
        crate::fault::Severity::Warning,
        c.board,
        refs,
        message,
        d,
    );
    said_params(&mut f, &c.lint, &c.subjects);
    f
}

/// The thresholds a finding was judged by, where a scope decides one.
fn said_params(f: &mut Finding, lints: &Lints, of: &scoped::Subjects) {
    let n = name(f.code);
    if rule(&n).is_some_and(|r| lints.scopes_params(r))
        && let Some(v) = of.of(f, |s| lints.params_json(&n, Some(s)))
    {
        f.details["params"] = v;
    }
}

/// A region of the board its own score is kept for: a room, or a
/// schematic block's parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    /// `room:<id>` or `block:<path>`.
    pub id: String,
    /// Its parts, by owner (`<board>:<label>`).
    pub parts: BTreeSet<String>,
    /// For a room, its ID, as the check's membership names it: items it
    /// puts inside are in it.
    pub room: Option<String>,
}

/// The board's regions and its parts.
#[derive(Clone, Debug, Default)]
pub struct Regions {
    pub regions: Vec<Region>,
    /// Every part, by owner.
    pub parts: BTreeSet<String>,
}

impl Regions {
    /// The rooms, then the blocks when the design has more than one: a
    /// part's block is its occurrence's path less its last step.
    pub fn of(c: &BoardCheck) -> Regions {
        let s = &c.shapes;
        let mut parts = BTreeSet::new();
        let mut blocks: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut add = |owner: &str, occurrence: &str| {
            parts.insert(owner.to_owned());
            let block = occurrence.rsplit_once('/').map_or("", |(b, _)| b);
            blocks
                .entry(block.to_owned())
                .or_default()
                .insert(owner.to_owned());
        };
        for cy in &s.courtyards {
            add(&cy.owner, &cy.occurrence);
        }
        // A board hole's ring is a pad of no part.
        for p in s.pads.iter().filter(|p| p.hole.is_none()) {
            if let Some((owner, _)) = p.reference.rsplit_once('/') {
                add(owner, &p.occurrence);
            }
        }
        let mut regions = Vec::new();
        for r in &s.rooms {
            let inside: BTreeSet<String> = parts
                .iter()
                .filter(|o| {
                    c.rules
                        .rooms
                        .by
                        .get(*o)
                        .is_some_and(|m| m.inside.contains(&r.id))
                })
                .cloned()
                .collect();
            regions.push(Region {
                id: format!("room:{}", r.id),
                parts: inside,
                room: Some(r.id.clone()),
            });
        }
        if blocks.len() > 1 {
            for (b, ps) in blocks {
                let id = if b.is_empty() {
                    "block:/".to_owned()
                } else {
                    format!("block:{b}")
                };
                regions.push(Region {
                    id,
                    parts: ps,
                    room: None,
                });
            }
        }
        Regions { regions, parts }
    }

    /// The region of `id` (`room:<id>`, `block:<path>`, or a bare room
    /// ID).
    pub fn get(&self, id: &str) -> Option<&Region> {
        self.regions
            .iter()
            .find(|r| r.id == id || r.id == format!("room:{id}"))
    }
}

/// The owner a reference names, when it is a part or one of its pads
/// (`b:R1`, `b:R1/2`) rather than a track, via or other object.
fn owner_of<'a>(r: &'a str, parts: &BTreeSet<String>) -> Option<&'a str> {
    if parts.contains(r) {
        return Some(r);
    }
    let (o, _) = r.rsplit_once('/')?;
    parts.contains(o).then_some(o)
}

impl Region {
    /// Whether `f` is in it: a part it names is, or (in a room) an item
    /// it names lies inside.
    fn holds(&self, f: &Finding, c: &BoardCheck, parts: &BTreeSet<String>) -> bool {
        f.refs.iter().any(|r| {
            owner_of(r, parts).is_some_and(|o| self.parts.contains(o))
                || self.room.as_ref().is_some_and(|room| {
                    c.rules
                        .rooms
                        .by
                        .get(r)
                        .is_some_and(|m| m.inside.contains(room))
                })
        })
    }
}

/// A score: 100 less the points, spread over the parts (question 1895).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Score {
    pub value: u32,
    pub points: i64,
    pub parts: usize,
    pub normalise_per: u32,
}

impl Score {
    pub fn of(points: i64, parts: usize, normalise_per: u32) -> Score {
        let d = (parts as i64).max(normalise_per as i64).max(1);
        // Rounded to the nearest, half up.
        let penalty = (points * 20 + d) / (2 * d);
        Score {
            value: (100 - penalty).clamp(0, 100) as u32,
            points,
            parts,
            normalise_per,
        }
    }
}

/// A region's score.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RegionScore {
    pub region: String,
    #[serde(flatten)]
    pub score: Score,
    pub findings: usize,
}

/// The board linted: its findings priced, its score and its regions'.
#[derive(Clone, Debug, PartialEq)]
pub struct Linted {
    /// By points, most first, then by ID.
    pub findings: Vec<Finding>,
    pub score: Score,
    pub per_region: Vec<RegionScore>,
    /// Rules a preference turned off.
    pub notes: Vec<String>,
}

/// The DRC codes board lint prices, and the lint code each becomes.
const PRICED: [(Code, Code); 3] = [
    (Code::DrcUnderPart, Code::PcbUnderPart),
    (Code::DrcReferenceSplit, Code::PcbSplitCrossing),
    (Code::DrcReferenceVoid, Code::PcbUnreferenced),
];

/// The DRC code lint rule `code` prices the findings of, when it does.
pub(crate) fn priced_from(code: &str) -> Option<Code> {
    (PRICED.iter())
        .find(|(_, to)| name(*to) == code)
        .map(|(from, _)| *from)
}

/// The `lint_mandatory` errors of `raw`'s findings (ryueda 16.I): one for
/// each finding of a rule `must` names, with the layer that says so. Its ID
/// is of the rule and what the finding names, so two rules' findings of one
/// part are two, and a waiver holds one. The fills' necks, which only
/// `board lint` finds, aren't among them.
pub(crate) fn mandatory(
    raw: &[std::sync::Arc<Finding>],
    must: &[(Code, Layer)],
    users: &[String],
    board: &str,
) -> Vec<Finding> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for f in raw {
        let code = (PRICED.iter())
            .find(|(from, _)| *from == f.code)
            .map_or(f.code, |(_, to)| *to);
        let user = (f.details["rule"].as_str())
            .filter(|r| code == Code::LintRule && users.iter().any(|u| u == r));
        let layer = must.iter().find(|(c, _)| *c == code).map(|(_, l)| l);
        if (layer.is_none() && user.is_none()) || !seen.insert(f.id.as_str()) {
            continue;
        }
        let n = user.map_or_else(|| name(code), str::to_owned);
        let layer = layer.map_or_else(|| f.details["layer"].clone(), |l| json!(l.word()));
        let details = if is_lint(f.code) {
            json!({
                "rule": n, "code": called(f), "layer": layer,
                "measured": f.details["measured"],
                "limit": f.details["limit"],
                "unit": f.details["unit"],
                "finding": f.details,
            })
        } else {
            json!({
                "rule": n, "code": n, "layer": layer,
                "finding": {"drc": f.id, "drc_details": f.details},
            })
        };
        let who = match layer.as_str() {
            Some("org") => "the organisation",
            Some("lib") => "its library",
            _ => "the project",
        };
        let mut made = super::drc::finding(
            Code::LintMandatory,
            crate::fault::Severity::Error,
            board,
            f.refs.clone(),
            format!("{} ({who} makes {n} mandatory)", f.message),
            details,
        );
        let mut of = f.refs.clone();
        of.push(format!("rule:{n}"));
        made.id = super::drc::finding_id(Code::LintMandatory, board, &of);
        out.push(made);
    }
    out
}

/// Whether no preference leaves rule `n` on anywhere.
fn always_off(lints: &Lints, n: &str) -> bool {
    (lints.severity(n).0.iter()).all(|o| o.value == Severity::Off)
}

/// What [`Sums`] don't count that [`lint`] does, each by its rule (#2793).
fn left_out(c: &BoardCheck, lints: &Lints) -> Option<&'static str> {
    (!always_off(lints, &name(Code::PcbPlaneFragmented)) && planes::looks_for_necks(c, lints))
        .then_some("pcb_plane_fragmented: pours' narrow necks, which only `board lint` looks for")
}

/// Adds the fills' necks to `pcb_plane_fragmented`: each a unit of its
/// pour's finding, which a pour in one piece gets for them.
fn add_necks(c: &BoardCheck, lints: &Lints, prices: &Prices, all: &mut Vec<Finding>) {
    let board = prices.of.board();
    let code = Code::PcbPlaneFragmented;
    let n = name(code);
    if always_off(lints, &n) {
        return;
    }
    let least = lints.param(&n, "neck_min_nm");
    for (pour, (layer, net, at)) in c.necks.get_or_init(|| planes::necks(c, lints)) {
        let id = pour.rsplit_once('/').map_or(pour.as_str(), |x| x.1);
        let k = at.len() as i64;
        let least = least.value(|| prices.of.object(pour).unwrap_or_default());
        let places: Vec<[i64; 2]> = at.iter().map(|p| [p.x, p.y]).collect();
        let said = format!(
            "{k} neck{} under {}, the first at ({}, {})",
            if k == 1 { "" } else { "s" },
            crate::textconv::mm(least),
            crate::textconv::mm(at[0].x),
            crate::textconv::mm(at[0].y)
        );
        let held = all
            .iter_mut()
            .find(|f| f.code == code && f.refs.first() == Some(pour));
        if let Some(f) = held {
            let units = f.details["units"].as_i64().unwrap_or(0) + k;
            f.message = format!("{}, with {said}", f.message);
            f.details["units"] = json!(units);
            f.details["measured"] = json!(units);
            f.details["necks"] = json!(places);
            continue;
        }
        let mut f = super::drc::finding(
            code,
            crate::fault::Severity::Warning,
            board,
            vec![pour.clone()],
            format!("pour {id} of {net} on {layer} has {said}"),
            json!({
                "lint": true,
                "units": k,
                "measured": k,
                "limit": 0,
                "unit": "count",
                "params": lints.params_json(&n, None),
                "pour": id,
                "layer": layer,
                "fragments": 0,
                "necks": places,
            }),
        );
        said_params(&mut f, lints, &prices.of);
        all.push(f);
    }
}

/// The board `c` is of, as its findings name it.
fn board_of(c: &BoardCheck) -> String {
    c.raw
        .first()
        .map(|f| f.board.clone())
        .unwrap_or_else(|| c.shapes.id.clone())
}

/// The DRC findings lint prices, each once.
fn priced(c: &BoardCheck) -> impl Iterator<Item = &std::sync::Arc<Finding>> {
    let mut seen = BTreeSet::new();
    (c.raw.iter())
        .filter(|f| PRICED.iter().any(|(from, _)| *from == f.code))
        .filter(move |f| seen.insert(f.id.as_str()))
}

/// A DRC finding lint prices, as its own.
fn as_lint(f: &Finding, lints: &Lints, of: &scoped::Subjects) -> Finding {
    let to = (PRICED.iter())
        .find(|(from, _)| *from == f.code)
        .map_or(f.code, |(_, to)| *to);
    let mut made = super::drc::finding(
        to,
        crate::fault::Severity::Warning,
        of.board(),
        f.refs.clone(),
        f.message.clone(),
        json!({
            "lint": true,
            "units": 1,
            "measured": 1,
            "limit": 0,
            "unit": "count",
            "params": lints.params_json(&name(to), None),
            "drc": f.id,
            "drc_details": f.details,
        }),
    );
    said_params(&mut made, lints, of);
    made
}

/// What a rule's findings cost: its weights and severities.
type Offered<'a> = (scoped::Offers<'a, i64>, scoped::Offers<'a, Severity>);

/// The prices of a check's findings: each rule's weights and severities
/// looked up once, and a finding's subject made only for a rule some scope
/// prices.
struct Prices<'a> {
    lints: &'a Lints,
    of: scoped::Subjects<'a>,
    by: std::cell::RefCell<Vec<(Code, std::rc::Rc<Offered<'a>>)>>,
}

/// A finding's price: its points, its severity, and what set that.
struct Price<'a> {
    points: i64,
    severity: Severity,
    by: scoped::Offer<'a, Severity>,
}

impl<'a> Prices<'a> {
    fn new(c: &'a BoardCheck, lints: &'a Lints, board: &'a str) -> Prices<'a> {
        Prices {
            lints,
            of: scoped::Subjects::new(&c.rules, &c.shapes, board),
            by: Default::default(),
        }
    }

    fn price(&self, f: &Finding) -> Price<'a> {
        // A user rule is one weight and one severity, its layers settled.
        if f.code == Code::LintRule {
            use crate::rulelang::rule::Severity as Level;
            let e = f.details["rule"].as_str().and_then(|r| self.lints.user(r));
            let severity = match e.map(|e| e.severity) {
                Some(Level::Off) | None => Severity::Off,
                Some(Level::Error) => Severity::Error,
                Some(Level::Warning | Level::Preference) => Severity::Warning,
            };
            return Price {
                points: e.map_or(0, |e| e.weight),
                severity,
                by: scoped::Offer {
                    scope: None,
                    value: severity,
                    source: scoped::Source::Default,
                },
            };
        }
        let held = (self.by.borrow().iter())
            .find(|(c, _)| *c == f.code)
            .map(|(_, o)| o.clone());
        let o = held.unwrap_or_else(|| {
            let n = name(f.code);
            let o = std::rc::Rc::new((self.lints.weight(&n), self.lints.severity(&n)));
            self.by.borrow_mut().push((f.code, o.clone()));
            o
        });
        let (weight, severity) = &*o;
        let (w, s) = if weight.scoped() || severity.scoped() {
            (self.of)
                .of(f, |s| (*weight.of(s), *severity.of(s)))
                .unwrap_or((*weight.whole(), *severity.whole()))
        } else {
            (*weight.whole(), *severity.whole())
        };
        Price {
            points: w.value * f.details["units"].as_i64().unwrap_or(1),
            severity: s.value,
            by: s,
        }
    }
}

/// A finding with its points and severity.
fn at_price(mut f: Finding, points: i64, severity: Severity) -> Finding {
    f.severity = match severity {
        Severity::Error => crate::fault::Severity::Error,
        _ => crate::fault::Severity::Warning,
    };
    f.details["points"] = json!(points);
    f
}

/// What a write's lint delta is judged from: a check's lint, held by
/// pointer and only summed, without the fills' necks (too slow for every
/// write, so a delta never counts them). Its score is therefore the
/// board's as a write sees it, and says what it leaves out; `board lint`
/// answers the whole one.
#[derive(Clone, Debug)]
pub struct Sums {
    pub score: Score,
    left_out: Option<&'static str>,
    /// Every finding priced, by ID, those a preference turns off too: they
    /// are left out of what is said, and needn't be priced again.
    found: std::sync::Arc<[Sum]>,
}

/// A finding summed.
#[derive(Clone, Debug)]
struct Sum {
    /// The check's finding it is made from: itself, or DRC's that lint
    /// prices as its own.
    from: std::sync::Arc<Finding>,
    finding: std::sync::Arc<Finding>,
    points: i64,
    severity: Severity,
}

impl Sum {
    fn on(&self) -> bool {
        self.severity != Severity::Off
    }

    fn priced(&self) -> Finding {
        at_price((*self.finding).clone(), self.points, self.severity)
    }
}

/// The sums last made of a check or of the ones it was edited from (ryueda
/// 16.K, #2367): a finding the edits kept, by pointer, keeps its price.
#[derive(Debug, Default)]
pub(crate) struct Kept(std::sync::Mutex<Option<Last>>);

#[derive(Clone, Debug)]
struct Last {
    /// The preferences they were made under.
    under: blake3::Hash,
    sums: Sums,
    /// What the edits since changed, by reference: a finding about one of
    /// these is priced again, whoever holds it. `None` where nothing was
    /// edited since, so the sums are the check's own.
    edited: Option<BTreeSet<String>>,
}

impl Clone for Kept {
    fn clone(&self) -> Kept {
        Kept(std::sync::Mutex::new(self.last().clone()))
    }
}

impl Kept {
    fn last(&self) -> std::sync::MutexGuard<'_, Option<Last>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// These, for the check an edit made: `refs` are everything it changed
    /// or changed the scopes' answers for (`Dirty::refs`).
    pub(crate) fn carried(self, refs: &BTreeSet<String>) -> Kept {
        if let Some(l) = &mut *self.last() {
            (l.edited.get_or_insert_default()).extend(refs.iter().cloned());
        }
        self
    }
}

#[cfg(test)]
thread_local! {
    /// How many findings were priced on this thread.
    static SUMMED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many findings [`Sums::of`] priced on this thread since last asked.
#[cfg(test)]
pub(crate) fn summed() -> usize {
    SUMMED.replace(0)
}

#[cfg(test)]
thread_local! {
    /// How many times [`Sums::of`] ran here.
    pub(crate) static RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Sums {
    pub fn of(c: &BoardCheck, lints: &Lints) -> Sums {
        #[cfg(test)]
        RUNS.with(|n| n.set(n.get() + 1));
        let under = blake3::hash(format!("{lints:?}").as_bytes());
        let last = c.sums.last().clone().filter(|l| l.under == under);
        let sums = match last {
            Some(l) if l.edited.is_none() => return l.sums,
            Some(l) => {
                let edited = l.edited.unwrap_or_default();
                let sums = Sums::made(c, lints, &l.sums.found, &edited);
                #[cfg(debug_assertions)]
                {
                    #[cfg(test)]
                    let n = SUMMED.get();
                    sums.hold_to(&Sums::made(c, lints, &[], &BTreeSet::new()));
                    #[cfg(test)]
                    SUMMED.set(n);
                }
                sums
            }
            None => Sums::made(c, lints, &[], &BTreeSet::new()),
        };
        *c.sums.last() = Some(Last {
            under,
            sums: sums.clone(),
            edited: None,
        });
        sums
    }

    /// Panics where these, some of them kept, aren't `fresh`.
    #[cfg(debug_assertions)]
    fn hold_to(&self, fresh: &Sums) {
        let all = |s: &Sums| -> Vec<_> {
            (s.found.iter())
                .map(|s| (s.finding.clone(), s.points, s.severity))
                .collect()
        };
        for (kept, new) in all(self).iter().zip(&all(fresh)) {
            assert!(kept == new, "a kept lint price: {kept:?}\nfresh: {new:?}");
        }
        assert_eq!(self.found.len(), fresh.found.len(), "kept lint sums");
        assert_eq!(self.score, fresh.score, "the kept lint sums' score");
        assert_eq!(
            self.left_out, fresh.left_out,
            "what the kept sums leave out"
        );
    }

    /// `c`'s findings summed: those in `was` by pointer, and about nothing
    /// in `edited`, at their price there.
    fn made(c: &BoardCheck, lints: &Lints, was: &[Sum], edited: &BTreeSet<String>) -> Sums {
        let board = board_of(c);
        let prices = Prices::new(c, lints, &board);
        let edited: std::collections::HashSet<&str> = edited.iter().map(String::as_str).collect();
        let stale = |f: &Finding| {
            let named = |r: &str| {
                edited.contains(r)
                    || (!r.contains(':') && edited.contains(&*format!("{board}:{r}")))
            };
            f.refs.iter().any(|r| edited.contains(r.as_str()))
                || ["pad", "part", "capacitor"].iter().any(|k| {
                    [&f.details[*k], &f.details["drc_details"][*k]]
                        .iter()
                        .any(|v| v.as_str().is_some_and(named))
                })
        };
        // Each of `was` by what it was made from. Held, so no other finding
        // has its address.
        let at = |f: &std::sync::Arc<Finding>| std::sync::Arc::as_ptr(f) as usize;
        let by: std::collections::HashMap<usize, usize> = (was.iter().enumerate())
            .filter(|(_, s)| edited.is_empty() || !stale(&s.finding))
            .map(|(i, s)| (at(&s.from), i))
            .collect();
        let mut stands = vec![false; was.len()];
        let mut new = Vec::new();
        let mut sum = |from: &std::sync::Arc<Finding>, finding: std::sync::Arc<Finding>| {
            #[cfg(test)]
            SUMMED.set(SUMMED.get() + 1);
            let p = prices.price(&finding);
            new.push(Sum {
                from: from.clone(),
                finding,
                points: p.points,
                severity: p.severity,
            });
        };
        for f in &c.lint {
            match by.get(&at(f)) {
                Some(&i) => stands[i] = true,
                None => sum(f, f.clone()),
            }
        }
        for f in priced(c) {
            match by.get(&at(f)) {
                Some(&i) => stands[i] = true,
                None => sum(f, std::sync::Arc::new(as_lint(f, lints, &prices.of))),
            }
        }
        // Both by ID, so they merge.
        new.sort_by(|a, b| a.finding.id.cmp(&b.finding.id));
        let mut found = Vec::with_capacity(was.len() + new.len());
        let mut new = new.into_iter().peekable();
        for (s, _) in was.iter().zip(&stands).filter(|(_, on)| **on) {
            while let Some(n) = new.next_if(|n| n.finding.id < s.finding.id) {
                found.push(n);
            }
            found.push(s.clone());
        }
        found.extend(new);
        let points = found.iter().filter(|s| s.on()).map(|s| s.points).sum();
        // Its parts, as `Regions::of` counts them.
        let s = &c.shapes;
        let parts: std::collections::HashSet<&str> = s
            .courtyards
            .iter()
            .map(|c| c.owner.as_str())
            .chain(
                s.pads
                    .iter()
                    .filter(|p| p.hole.is_none())
                    .filter_map(|p| p.reference.rsplit_once('/').map(|x| x.0)),
            )
            .collect();
        Sums {
            score: Score::of(points, parts.len(), lints.normalise_per()),
            left_out: left_out(c, lints),
            found: found.into(),
        }
    }

    /// Those no preference turns off, by ID.
    fn on(&self) -> impl Iterator<Item = &Sum> {
        self.found.iter().filter(|s| s.on())
    }

    /// The findings, priced, by ID.
    pub fn findings(&self) -> Vec<Finding> {
        self.on().map(Sum::priced).collect()
    }

    /// Says in `v`, whose `score` is these sums', what that leaves out.
    pub(crate) fn say_left_out(&self, v: &mut Value) {
        if let Some(what) = self.left_out {
            v["leaves_out"] = json!([what]);
        }
    }

    /// Whether `other` has the same findings and score.
    pub fn same(&self, other: &Sums) -> bool {
        let id = |s: &'_ Sum| s.finding.id.clone();
        self.score == other.score
            && self.left_out == other.left_out
            && (std::sync::Arc::ptr_eq(&self.found, &other.found)
                || self.on().map(id).eq(other.on().map(id)))
    }

    /// What moved from `before` to this, as [`delta`] answers it. With
    /// nothing before, everything is added and the score moved by `null`.
    pub fn since(&self, before: Option<&Sums>, cut: bool) -> Value {
        let mut added = Vec::new();
        let mut removed = Vec::new();
        // Both by ID: one walk in step.
        let mut was = before.into_iter().flat_map(Sums::on).peekable();
        for s in self.on() {
            while let Some(w) = was.next_if(|w| w.finding.id < s.finding.id) {
                removed.push(w.finding.id.as_str());
            }
            if was.next_if(|w| w.finding.id == s.finding.id).is_none() {
                added.push(s.priced());
            }
        }
        removed.extend(was.map(|w| w.finding.id.as_str()));
        let mut v = moved(
            &self.score,
            before.map(|b| &b.score),
            &added.iter().collect::<Vec<_>>(),
            &removed,
            cut,
        );
        self.say_left_out(&mut v);
        v
    }
}

/// A rule (or what several share) under its own profile stage, inside its
/// module's `lint.*`: what a write's lint is made of.
fn timed<T>(stage: &'static str, f: impl FnOnce() -> T) -> T {
    let _s = crate::profile::stage(stage);
    f()
}

/// The board's lint: the check's lint findings and the DRC findings it
/// prices (before `rules.json`'s severities drop any), each priced at its
/// weight times its units with its severity, those a preference turns
/// off left out and named; the score over the board's parts, and each
/// region's over its own.
pub fn lint(c: &BoardCheck, lints: &Lints, regions: &Regions) -> Linted {
    lint_of(
        c,
        c.lint.iter().map(|f| (**f).clone()).collect(),
        lints,
        regions,
    )
}

/// The board's lint as it would be under `lints`, whose user rules aren't
/// the check's (ryueda 16.I): those are judged now, and the built-in ones'
/// findings are the check's.
pub(crate) fn lint_under(
    p: &crate::project::Project,
    b: &super::load::BoardFiles,
    c: &BoardCheck,
    lints: &Lints,
    regions: &Regions,
) -> Result<Linted> {
    let mut all: Vec<Finding> = (c.lint.iter())
        .filter(|f| f.code != Code::LintRule)
        .map(|f| (**f).clone())
        .collect();
    all.extend(asked(p, b, c, &lints.rules().iter().collect::<Vec<_>>())?);
    Ok(lint_of(c, all, lints, regions))
}

/// [`lint`] of the lint findings `all`, not yet priced.
fn lint_of(c: &BoardCheck, mut all: Vec<Finding>, lints: &Lints, regions: &Regions) -> Linted {
    let _s = crate::profile::stage("lint.price");
    let board = board_of(c);
    let prices = Prices::new(c, lints, &board);
    add_necks(c, lints, &prices, &mut all);
    all.extend(priced(c).map(|f| as_lint(f, lints, &prices.of)));
    let mut off = BTreeSet::new();
    let mut findings = Vec::new();
    for f in all {
        let p = prices.price(&f);
        if p.severity == Severity::Off {
            off.insert(turned_off(&called(&f), &p.by));
        } else {
            findings.push(at_price(f, p.points, p.severity));
        }
    }
    let points = |f: &Finding| f.details["points"].as_i64().unwrap_or(0);
    findings.sort_by(|a, b| points(b).cmp(&points(a)).then_with(|| a.id.cmp(&b.id)));
    let norm = lints.normalise_per();
    let total: i64 = findings.iter().map(points).sum();
    let per_region = regions
        .regions
        .iter()
        .map(|r| {
            let mine: Vec<&Finding> = findings
                .iter()
                .filter(|f| r.holds(f, c, &regions.parts))
                .collect();
            RegionScore {
                region: r.id.clone(),
                score: Score::of(mine.iter().map(|f| points(f)).sum(), r.parts.len(), norm),
                findings: mine.len(),
            }
        })
        .collect();
    Linted {
        score: Score::of(total, regions.parts.len(), norm),
        findings,
        per_region,
        notes: off.into_iter().collect(),
    }
}

/// Which preference turned a finding's rule off, and where it holds.
fn turned_off(n: &str, by: &scoped::Offer<Severity>) -> String {
    use scoped::{Layer, Source};
    let file = |l: Layer| match l {
        Layer::Board => "lint.json",
        Layer::Project => "the project's lint.json",
        Layer::Org => "the organisation's style",
    };
    match by.source {
        Source::Scoped(l, id) => format!(
            "{n} is off where {} (scoped preference {id} in {})",
            by.scope.map(|q| json!(q).to_string()).unwrap_or_default(),
            file(l)
        ),
        Source::Of(l) => format!("{n} is off (severity.{n} = off in {})", file(l)),
        Source::Default => format!("{n} is off"),
    }
}

impl Linted {
    /// Narrowed to `region`'s findings and score.
    pub fn in_region(mut self, r: &Region, c: &BoardCheck, regions: &Regions) -> Linted {
        self.findings.retain(|f| r.holds(f, c, &regions.parts));
        if let Some(s) = self.per_region.iter().find(|s| s.region == r.id) {
            self.score = s.score.clone();
        }
        self.per_region.retain(|s| s.region == r.id);
        self
    }

    /// The score's JSON: its terms and the formula.
    pub fn score_json(&self) -> Value {
        json!({
            "value": self.score.value,
            "points": self.score.points,
            "parts": self.score.parts,
            "normalise_per": self.score.normalise_per,
            "formula": "100 - round(points * 10 / max(normalise_per, parts)), floored at 0",
            "per_region": self.per_region,
        })
    }

    /// How many findings are errors, and how many warnings.
    pub fn counts(&self) -> (usize, usize) {
        let e = self
            .findings
            .iter()
            .filter(|f| f.severity == crate::fault::Severity::Error)
            .count();
        (e, self.findings.len() - e)
    }
}

/// What a change did to a board's lint: the score after it and how far it
/// moved, the findings it added and the IDs of those it removed; cut to
/// counts and the first five (`cut`), as DRC's delta is.
pub fn delta(before: &Linted, after: &Linted, cut: bool) -> Value {
    let was: BTreeSet<&str> = before.findings.iter().map(|f| f.id.as_str()).collect();
    let is: BTreeSet<&str> = after.findings.iter().map(|f| f.id.as_str()).collect();
    let added: Vec<&Finding> = after
        .findings
        .iter()
        .filter(|f| !was.contains(f.id.as_str()))
        .collect();
    let removed: Vec<&str> = was.iter().copied().filter(|i| !is.contains(i)).collect();
    moved(&after.score, Some(&before.score), &added, &removed, cut)
}

/// A lint delta's JSON.
fn moved(
    score: &Score,
    before: Option<&Score>,
    added: &[&Finding],
    removed: &[&str],
    cut: bool,
) -> Value {
    let mut v = json!({
        "score": score.value,
        "delta": before.map(|b| i64::from(score.value) - i64::from(b.value)),
    });
    if cut {
        v["added"] = added.iter().take(5).map(|f| short(f)).collect();
        v["added_count"] = json!(added.len());
        v["removed"] = json!(removed.iter().take(5).collect::<Vec<_>>());
        v["removed_count"] = json!(removed.len());
    } else {
        v["added"] = json!(added);
        v["removed"] = json!(removed);
    }
    v
}

/// A finding as a brief answer lists it.
pub(crate) fn short(f: &Finding) -> Value {
    let mut v = json!({"id": f.id, "code": f.code, "refs": f.refs, "message": f.message,
           "points": f.details["points"]});
    if f.code == Code::LintRule {
        v["rule"] = f.details["rule"].clone();
    }
    v
}

/// The error a request naming an unknown rule in its `param` gets: the
/// rules there are.
pub fn unknown_rule(code: &str, param: &str) -> Error {
    Error::new(
        Code::NotFound,
        format!("{code} isn't a board lint rule; the error's codes lists them"),
    )
    .with("param", param)
    .with("codes", RULES.iter().map(|r| r.code()).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalogue_is_the_codes() {
        assert_eq!(RULES.len(), 28);
        for r in &RULES {
            let code: Code = serde_json::from_value(json!(r.code())).unwrap_or_else(|e| {
                panic!("{} isn't a code: {e}", r.code());
            });
            assert!(is_lint(code), "{}", r.code());
            assert_eq!(name(code), r.code());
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
        for (r, c) in RULES.iter().zip(CODES) {
            assert_eq!(name(c), r.code(), "CODES in RULES' order");
        }
    }

    #[test]
    fn prefs_read_their_values_and_defaults() {
        use scoped::{Layer, Source};
        let mut p = Prefs::default();
        let read = |p: &Prefs| {
            let l = Lints::from(p.clone());
            let (a, b) = (
                l.param("pcb_decap_far", "loop_max_nm").whole().value,
                l.weight("pcb_decap_far").whole().value,
            );
            assert_eq!(
                l.weight("pcb_decap_far").whole().source,
                if p.is_empty() {
                    Source::Default
                } else {
                    Source::Of(Layer::Board)
                }
            );
            (a, b)
        };
        assert_eq!(read(&p), (5_000_000, 5));
        p.params
            .entry("pcb_decap_far".into())
            .or_default()
            .insert("loop_max_nm".into(), 8_000_000);
        p.weights.insert("pcb_decap_far".into(), 9);
        assert_eq!(read(&p), (8_000_000, 9));
        assert_eq!(
            Lints::from(p.clone()).params_json("pcb_decap_far", None)["loop_max_nm"],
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
        let l = Lints::from(p.clone());
        assert_eq!(l.severity("pcb_jog").whole().value, Severity::Error);
        assert_eq!(l.normalise_per(), 20);
        assert!(Prefs::default().is_empty());
    }
    #[test]
    fn the_score_spreads_points_over_at_least_ten_parts() {
        // 100 less points × 10 / max(10, parts), rounded, floored at 0.
        assert_eq!(Score::of(0, 0, 10).value, 100);
        assert_eq!(Score::of(5, 0, 10).value, 95);
        assert_eq!(Score::of(5, 10, 10).value, 95);
        assert_eq!(
            Score::of(5, 20, 10).value,
            97,
            "a penalty of 2.5 rounds up to 3"
        );
        assert_eq!(Score::of(4, 20, 10).value, 98);
        assert_eq!(Score::of(3, 20, 10).value, 98, "1.5 rounds up to 2");
        assert_eq!(Score::of(11, 11, 10).value, 90);
        assert_eq!(Score::of(500, 10, 10).value, 0, "floored");
        assert_eq!(Score::of(10, 10, 20).value, 95, "normalise_per");
    }

    #[test]
    fn a_placed_board_lints_with_its_parts_counted() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let c = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let r = Regions::of(&c);
        assert!(!r.parts.is_empty());
        let l = lint(&c, &Lints::default(), &r);
        assert_eq!(l.score.parts, r.parts.len());
        let points: i64 = l
            .findings
            .iter()
            .map(|f| f.details["points"].as_i64().unwrap())
            .sum();
        assert_eq!(l.score.points, points);
        for f in &l.findings {
            assert!(is_lint(f.code), "{f:?}");
        }
        for f in &c.findings {
            assert!(!is_lint(f.code), "DRC's findings hold no lint: {f:?}");
        }
    }

    /// A plated hole's ring is a pad of no part, with a ring, tented or
    /// without one (ryueda 25.B): it neither spreads the score further nor
    /// makes a block of its own.
    #[test]
    fn a_boards_holes_are_no_parts() {
        use crate::board::shapes::tests::{placed, placed_with};
        let hole = |id: &str, x: i64, more: &str| {
            (
                format!("boards/b/holes/{id}.json"),
                format!(
                    r#"{{"at":[{x},40000000],"drill_nm":600000,"format":4,"kind":"ryueda.hole","plated":true{more}}}"#
                ),
            )
        };
        let (_d, p, id) = placed();
        let bare = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let (_d, p, id) = placed_with(&[
            hole("ring", 10_000_000, r#","pad_nm":1000000"#),
            hole("tented", 20_000_000, r#","pad_nm":1000000,"tented":true"#),
            hole("bare", 30_000_000, ""),
        ]);
        let c = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        assert_eq!(c.shapes.pads.iter().filter(|p| p.hole.is_some()).count(), 2);
        let (was, now) = (Regions::of(&bare), Regions::of(&c));
        assert_eq!(was.parts, now.parts);
        assert_eq!(was.regions, now.regions);
        let l = lint(&c, &Lints::default(), &now);
        assert_eq!(l.score.parts, was.parts.len());
        assert_eq!(
            Sums::of(&c, &Lints::default()).score.parts,
            l.score.parts,
            "a write's sum counts them alike"
        );
    }
}
