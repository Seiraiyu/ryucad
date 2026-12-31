//! KiCad's DRC severities (`rule_severities` in the project) as a board's
//! own (ryueda 16.J): written where they differ from what ryueda gives the
//! same fault. A check the project ignores is off here too, and always
//! said first, so a quiet board misleads nobody.

use super::project::ProjectFile;
use crate::board::rules::{Level, NOT_SEVERABLE};
use crate::error::Code;
use crate::import::model::{Board, Note};
use Level::{Error, Warning};
use std::collections::BTreeMap;

/// KiCad 9's checks, the codes ryueda judges the same by, and the level
/// ryueda gives those (its strongest, where a code has more). No code: no
/// check of ryueda's is KiCad's.
pub const CHECKS: &[(&str, &[Code], Level)] = &[
    ("annular_width", &[Code::DrcAnnularRing], Error),
    ("assertion_failure", &[], Error),
    ("clearance", &[Code::DrcClearance], Error),
    ("connection_width", &[Code::PourNeck], Warning),
    ("copper_edge_clearance", &[Code::DrcEdgeClearance], Error),
    ("copper_sliver", &[Code::CopperSliver], Warning),
    ("courtyards_overlap", &[Code::DrcCourtyardOverlap], Error),
    ("creepage", &[Code::DrcCreepage], Error),
    ("diff_pair_gap_out_of_range", &[Code::DrcPairGap], Error),
    (
        "diff_pair_uncoupled_length_too_long",
        &[Code::DrcPairUncoupled],
        Error,
    ),
    ("drill_out_of_range", &[Code::DrcDrill], Error),
    ("duplicate_footprints", &[], Error),
    ("extra_footprint", &[], Error),
    ("footprint", &[], Error),
    ("footprint_filters_mismatch", &[], Error),
    ("footprint_symbol_mismatch", &[], Error),
    ("footprint_type_mismatch", &[], Error),
    ("generic_error", &[], Error),
    ("generic_warning", &[], Error),
    ("hole_clearance", &[Code::DrcHoleClearance], Error),
    ("hole_near_hole", &[Code::DrcHoleSpacing], Error),
    ("hole_to_hole", &[Code::DrcHoleSpacing], Error),
    ("holes_co_located", &[Code::DrcHoleSpacing], Error),
    ("invalid_outline", &[Code::BoardOutlineInvalid], Error),
    ("isolated_copper", &[], Error),
    ("item_on_disabled_layer", &[], Error),
    ("items_not_allowed", &[Code::DrcKeepout], Error),
    ("length_out_of_range", &[Code::DrcLength], Error),
    ("lib_footprint_issues", &[], Error),
    ("lib_footprint_mismatch", &[], Error),
    ("malformed_courtyard", &[Code::DrcCourtyardOpen], Warning),
    ("microvia_drill_out_of_range", &[Code::DrcDrill], Error),
    ("mirrored_text_on_front_layer", &[], Error),
    ("missing_courtyard", &[], Error),
    ("missing_footprint", &[Code::BoardUnplaced], Error),
    ("net_conflict", &[], Error),
    ("nonmirrored_text_on_back_layer", &[], Error),
    ("npth_inside_courtyard", &[], Error),
    ("padstack", &[], Error),
    ("pth_inside_courtyard", &[], Error),
    ("shorting_items", &[Code::NetShort], Error),
    ("silk_edge_clearance", &[Code::SilkOffBoard], Warning),
    ("silk_over_copper", &[Code::SilkOverPad], Error),
    ("silk_overlap", &[Code::SilkOverlap], Warning),
    ("skew_out_of_range", &[Code::DrcPairSkew], Error),
    ("solder_mask_bridge", &[Code::DrcMaskClearance], Error),
    ("starved_thermal", &[Code::PourThermalStarved], Warning),
    ("text_height", &[Code::SilkTextSmall], Error),
    ("text_on_edge_cuts", &[], Error),
    ("text_thickness", &[Code::SilkTextSmall], Error),
    ("through_hole_pad_without_hole", &[], Error),
    ("too_many_vias", &[Code::RouteViaCount], Warning),
    ("track_angle", &[], Error),
    ("track_dangling", &[Code::CopperDangling], Error),
    ("track_segment_length", &[], Error),
    ("track_width", &[Code::DrcTrackWidth], Error),
    ("tracks_crossing", &[Code::NetShort], Error),
    ("unconnected_items", &[Code::NetOpen], Error),
    ("unresolved_variable", &[], Error),
    ("via_dangling", &[Code::CopperDangling], Error),
    ("zone_has_empty_net", &[], Error),
    ("zones_intersect", &[Code::DrcClearance], Error),
];

fn name(c: Code) -> String {
    serde_json::json!(c).as_str().unwrap_or_default().to_owned()
}

/// Sets `b`'s severities from the project's, and says what they are.
pub fn apply(pf: Option<&ProjectFile>, b: &mut Board, source: &str, notes: &mut Vec<Note>) {
    let Some(set) = pf.and_then(|p| p.design_settings["rule_severities"].as_object()) else {
        return;
    };
    let rank = |l: Level| match l {
        Error => 2,
        Warning => 1,
        Level::Off => 0,
    };
    // The strictest KiCad gives any check of a code's.
    let mut asked: BTreeMap<String, (Level, Level)> = BTreeMap::new();
    let (mut off, mut kept, mut unknown) = (Vec::new(), Vec::new(), Vec::new());
    for (check, level) in set {
        let level = match level.as_str() {
            Some("error") => Error,
            Some("warning") => Warning,
            Some("ignore") => Level::Off,
            _ => {
                unknown.push(check.clone());
                continue;
            }
        };
        if level == Level::Off {
            off.push(check.clone());
        }
        let Some((_, codes, own)) = CHECKS.iter().find(|c| c.0 == check) else {
            unknown.push(check.clone());
            continue;
        };
        for c in *codes {
            if NOT_SEVERABLE.contains(c) {
                if level != Error {
                    kept.push(check.clone());
                }
                continue;
            }
            let e = asked.entry(name(*c)).or_insert((level, *own));
            if rank(level) > rank(e.0) {
                e.0 = level;
            }
        }
    }
    let codes_off: Vec<&String> = asked
        .iter()
        .filter(|(_, (l, _))| *l == Level::Off)
        .map(|(c, _)| c)
        .collect();
    if !off.is_empty() {
        // Off in KiCad, yet judged here: another KiCad check of the same
        // code isn't off.
        let judged: Vec<&String> = off
            .iter()
            .filter(|n| {
                CHECKS.iter().any(|(c, codes, _)| {
                    c == n && codes.iter().any(|c| !codes_off.contains(&&name(*c)))
                })
            })
            .collect();
        notes.push(
            Note::warning(
                Code::ImportIgnored,
                source,
                "rule_severities",
                &format!(
                    "{} DRC check(s) are turned off in the project: {}. What they would find is not reported here either",
                    off.len(),
                    off.join(", ")
                ),
            )
            .with("reason", "checks_off")
            .with("checks", &off)
            .with("codes", &codes_off)
            .with("judged_anyway", judged),
        );
    }
    if !kept.is_empty() {
        notes.push(
            Note::warning(
                Code::ImportIgnored,
                source,
                "rule_severities",
                &format!(
                    "shorts and opens stay errors, whatever the project gives {}",
                    kept.join(", ")
                ),
            )
            .with("reason", "not_severable")
            .with("checks", &kept),
        );
    }
    if !unknown.is_empty() {
        notes.push(
            Note::warning(
                Code::ImportIgnored,
                source,
                "rule_severities",
                &format!("severities of no check known here: {}", unknown.join(", ")),
            )
            .with("reason", "unknown_check")
            .with("checks", &unknown),
        );
    }
    // Checks the project keeps on that nothing here judges.
    let nothing: Vec<&str> = CHECKS
        .iter()
        .filter(|(c, codes, _)| codes.is_empty() && set.get(*c).is_some_and(|l| l != "ignore"))
        .map(|c| c.0)
        .collect();
    if !nothing.is_empty() {
        notes.push(
            Note::warning(
                Code::ImportIgnored,
                source,
                "rule_severities",
                &format!(
                    "ryueda's DRC has no check of its own for {}",
                    nothing.join(", ")
                ),
            )
            .with("reason", "no_check")
            .with("checks", nothing),
        );
    }
    for (code, (level, own)) in asked {
        if level != own {
            b.severity.insert(code, level);
        }
    }
    b.checks_off = off;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(set: serde_json::Value) -> (Board, Vec<Note>) {
        let pf = ProjectFile {
            design_settings: serde_json::json!({ "rule_severities": set }),
            ..ProjectFile::default()
        };
        let mut b = Board::empty("b");
        let mut notes = Vec::new();
        apply(Some(&pf), &mut b, "demo.kicad_pro", &mut notes);
        (b, notes)
    }

    fn of<'a>(notes: &'a [Note], reason: &str) -> Option<&'a serde_json::Value> {
        notes
            .iter()
            .find(|n| n.0.error.details["reason"] == reason)
            .map(|n| &n.0.error.details["checks"])
    }

    /// The names the pinned projects use.
    const PINNED: &str = "annular_width clearance connection_width copper_edge_clearance
        copper_sliver courtyards_overlap creepage diff_pair_gap_out_of_range
        diff_pair_uncoupled_length_too_long drill_out_of_range duplicate_footprints
        extra_footprint footprint footprint_filters_mismatch footprint_symbol_mismatch
        footprint_type_mismatch hole_clearance hole_near_hole hole_to_hole holes_co_located
        invalid_outline isolated_copper item_on_disabled_layer items_not_allowed
        length_out_of_range lib_footprint_issues lib_footprint_mismatch malformed_courtyard
        microvia_drill_out_of_range mirrored_text_on_front_layer missing_courtyard
        missing_footprint net_conflict nonmirrored_text_on_back_layer npth_inside_courtyard
        padstack pth_inside_courtyard shorting_items silk_edge_clearance silk_over_copper
        silk_overlap skew_out_of_range solder_mask_bridge starved_thermal text_height
        text_on_edge_cuts text_thickness through_hole_pad_without_hole too_many_vias
        track_angle track_dangling track_segment_length track_width tracks_crossing
        unconnected_items unresolved_variable via_dangling zone_has_empty_net zones_intersect";

    #[test]
    fn every_kicad_check_has_a_code_or_is_named() {
        let names: Vec<&str> = PINNED.split_whitespace().collect();
        assert_eq!(names.len(), 59);
        assert!(CHECKS.windows(2).all(|w| w[0].0 < w[1].0), "in order, once");
        let raises = crate::board::drc::RAISES;
        for (check, codes, _) in CHECKS {
            for c in *codes {
                assert!(raises.contains(c), "{check}: DRC never raises {c:?}");
            }
        }
        for level in ["error", "warning"] {
            let set: serde_json::Map<String, serde_json::Value> = names
                .iter()
                .map(|n| ((*n).to_owned(), level.into()))
                .collect();
            let (b, notes) = run(set.into());
            assert!(of(&notes, "unknown_check").is_none(), "{notes:?}");
            let nothing = of(&notes, "no_check").unwrap().as_array().unwrap().len();
            let with = CHECKS
                .iter()
                .filter(|c| names.contains(&c.0) && !c.1.is_empty())
                .count();
            assert_eq!(nothing + with, 59);
            assert!(b.checks_off.is_empty());
            // Only what differs from ryueda's own is written.
            for (_, codes, own) in CHECKS {
                for c in codes.iter().filter(|c| !NOT_SEVERABLE.contains(c)) {
                    let want = if level == "error" { Error } else { Warning };
                    assert_eq!(
                        b.severity.get(&name(*c)),
                        (want != *own).then_some(&want),
                        "{c:?}"
                    );
                }
            }
        }
        let (_, notes) = run(serde_json::json!({"new_in_kicad_10": "error"}));
        assert_eq!(
            of(&notes, "unknown_check").unwrap(),
            &serde_json::json!(["new_in_kicad_10"])
        );
    }

    #[test]
    fn an_ignored_check_is_off_and_said() {
        let (b, notes) = run(serde_json::json!({
            "silk_overlap": "ignore", "missing_courtyard": "ignore",
            "via_dangling": "ignore", "track_dangling": "warning",
            "clearance": "error"
        }));
        assert_eq!(
            b.severity,
            [
                ("copper_dangling".to_owned(), Warning),
                ("silk_overlap".to_owned(), Level::Off)
            ]
            .into(),
            "the stricter of two on one code"
        );
        let want = ["missing_courtyard", "silk_overlap", "via_dangling"];
        assert_eq!(b.checks_off, want);
        let first = &notes[0].0.error;
        assert_eq!(first.details["reason"], "checks_off");
        assert_eq!(first.details["checks"], serde_json::json!(want));
        assert_eq!(
            first.details["judged_anyway"],
            serde_json::json!(["via_dangling"])
        );
        for w in want {
            assert!(first.message.contains(w), "{}", first.message);
        }
    }

    #[test]
    fn a_short_stays_an_error() {
        let (b, notes) = run(serde_json::json!({
            "shorting_items": "warning", "unconnected_items": "ignore"
        }));
        assert!(b.severity.is_empty(), "{:?}", b.severity);
        assert_eq!(
            of(&notes, "not_severable").unwrap(),
            &serde_json::json!(["shorting_items", "unconnected_items"])
        );
        assert_eq!(b.checks_off, ["unconnected_items"]);
        assert_eq!(
            notes[0].0.error.details["judged_anyway"],
            serde_json::json!(["unconnected_items"])
        );
    }
}
