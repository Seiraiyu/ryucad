//! `.kicad_dru`, KiCad's custom design rules, where ryueda's rule sets
//! say the same: a rule with no condition sets the board's defaults; one
//! whose condition names one net class (`A.NetClass == 'USB'`, with B's
//! the same, or either) sets that class's. Its constraints map when
//! ryueda has them (clearance, widths, holes, vias, edges, pairs,
//! lengths); anything else is dropped with the rule named, never
//! approximated. Later rules override earlier ones, as KiCad's do.

use super::Notes;
use super::sexpr::{self, Sexpr};
use crate::board::rules::{LengthRule, PairRule, RuleSet, ViaRule};
use crate::error::{Code, Result};
use crate::import::model::Note;
use std::collections::BTreeMap;

/// What a rule set gets from the file, and the least hole size it asks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dru {
    pub defaults: RuleSet,
    pub classes: BTreeMap<String, RuleSet>,
    pub hole_min: Option<i64>,
}

/// The class a condition names, or `None` (no condition), or why not.
fn class_of(condition: Option<&str>) -> std::result::Result<Option<String>, ()> {
    let Some(c) = condition else {
        return Ok(None);
    };
    let one = |t: &str| -> Option<String> {
        let t = t.trim();
        let rest = t
            .strip_prefix("A.NetClass")
            .or_else(|| t.strip_prefix("B.NetClass"))?
            .trim()
            .strip_prefix("==")?
            .trim();
        let q = rest.chars().next()?;
        if q != '\'' && q != '"' {
            return None;
        }
        rest.strip_prefix(q)?.strip_suffix(q).map(str::to_owned)
    };
    for sep in ["&&", "||"] {
        if let Some((a, b)) = c.split_once(sep) {
            return match (one(a), one(b)) {
                (Some(x), Some(y)) if x == y => Ok(Some(x)),
                _ => Err(()),
            };
        }
    }
    one(c).map(Some).ok_or(())
}

/// A constraint's value: its `min`, else its `opt`, else its `max`.
fn value(c: &Sexpr, notes: &mut Notes) -> Result<(Option<i64>, Option<i64>)> {
    let mut min = None;
    let mut opt = None;
    let mut max = None;
    for k in c.items() {
        let Some(h) = k.head() else { continue };
        let Some(v) = k.items().first().and_then(Sexpr::text) else {
            continue;
        };
        let v = v.trim_end_matches("mm");
        let n = crate::coord::exact(v, 1_000_000).map(|(n, r)| {
            if r {
                notes.rounded.insert(v.to_owned());
            }
            n
        });
        match h {
            "min" => min = n,
            "opt" => opt = n,
            "max" => max = n,
            _ => {}
        }
    }
    Ok((min.or(opt), max))
}

/// Reads a `.kicad_dru`.
pub fn read(text: &str, source: &str, notes: &mut Vec<Note>) -> Result<Dru> {
    let top = sexpr::parse(&format!("(dru {text})"))?;
    let mut out = Dru::default();
    let mut n = Notes::default();
    for rule in top.children("rule") {
        let name = rule.arg(0, "the rule's name").unwrap_or("").to_owned();
        let condition = rule.child("condition").and_then(|c| c.arg(0, "").ok());
        let drop = |notes: &mut Vec<Note>,
                    why: &str,
                    condition: Option<&str>,
                    constraint: Option<&str>| {
            let mut x = Note::warning(Code::ImportRuleDropped, source, &name, why);
            if let Some(c) = condition {
                x = x.with("condition", c);
            }
            if let Some(c) = constraint {
                x = x.with("constraint", c);
            }
            notes.push(x);
        };
        if rule.child("layer").is_some() {
            drop(
                notes,
                "a rule for some layers: ryueda's defaults and classes are every layer's",
                condition,
                None,
            );
            continue;
        }
        let Ok(class) = class_of(condition) else {
            drop(
                notes,
                "a condition ryueda's rule sets can't say",
                condition,
                None,
            );
            continue;
        };
        let set = match &class {
            Some(c) => out.classes.entry(c.clone()).or_default(),
            None => &mut out.defaults,
        };
        for c in rule.children("constraint") {
            let kind = c.arg(0, "the constraint").unwrap_or("");
            let (v, max) = value(c, &mut n)?;
            match kind {
                "clearance" => set.clearance_nm = v,
                "track_width" => set.track_width_nm = v,
                "hole_clearance" => set.hole_clearance_nm = v,
                "edge_clearance" => set.edge_clearance_nm = v,
                "hole_size" => out.hole_min = v.min(out.hole_min).or(v),
                "via_diameter" => {
                    if let Some(d) = v {
                        let drill = set.via.map_or(d / 2, |x| x.drill_nm);
                        set.via = Some(ViaRule {
                            drill_nm: drill,
                            diameter_nm: d,
                        });
                    }
                }
                "diff_pair_gap" => set.pair.get_or_insert_with(PairRule::default).gap_nm = v,
                "diff_pair_uncoupled" => {
                    set.pair
                        .get_or_insert_with(PairRule::default)
                        .uncoupled_max_nm = max.or(v)
                }
                "skew" => set.pair.get_or_insert_with(PairRule::default).skew_max_nm = max.or(v),
                "length" => {
                    set.length = Some(LengthRule {
                        min_nm: v,
                        max_nm: max,
                        ..LengthRule::default()
                    })
                }
                other => drop(
                    notes,
                    "a constraint ryueda's rule sets don't have",
                    condition,
                    Some(other),
                ),
            }
        }
    }
    notes.extend(n.faults(source).into_iter().map(Note));
    Ok(out)
}

/// `b` laid over `a`: what `b` sets wins.
pub fn over(a: &RuleSet, b: &RuleSet) -> RuleSet {
    RuleSet {
        clearance_nm: b.clearance_nm.or(a.clearance_nm),
        track_width_nm: b.track_width_nm.or(a.track_width_nm),
        via: b.via.or(a.via),
        hole_clearance_nm: b.hole_clearance_nm.or(a.hole_clearance_nm),
        edge_clearance_nm: b.edge_clearance_nm.or(a.edge_clearance_nm),
        pair: match (a.pair, b.pair) {
            (Some(x), Some(y)) => Some(PairRule {
                gap_nm: y.gap_nm.or(x.gap_nm),
                width_nm: y.width_nm.or(x.width_nm),
                uncoupled_max_nm: y.uncoupled_max_nm.or(x.uncoupled_max_nm),
                skew_max_nm: y.skew_max_nm.or(x.skew_max_nm),
                via_pitch_nm: y.via_pitch_nm.or(x.via_pitch_nm),
            }),
            (x, y) => y.or(x),
        },
        length: b.length.or(a.length),
        via_in_pad: b.via_in_pad.or(a.via_in_pad),
        ..a.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRU: &str = r#"(version 1)
      (rule "w" (constraint track_width (min 0.15mm)))
      (rule "c" (condition "A.NetClass == 'USB'") (constraint clearance (min 0.2mm)))
      (rule "both" (condition "A.NetClass == 'USB' && B.NetClass == 'USB'") (constraint diff_pair_gap (opt 0.15mm)))
      (rule "hole" (constraint hole_size (min 0.3mm)))
      (rule "inner" (layer inner) (constraint clearance (min 0.3mm)))
      (rule "area" (condition "A.insideArea('X')") (constraint clearance (min 0.5mm)))
      (rule "thermal" (constraint thermal_spoke_width (min 0.2mm)))"#;

    #[test]
    fn rules_map_where_ryueda_says_the_same() {
        let mut notes = Vec::new();
        let d = read(DRU, "demo.kicad_dru", &mut notes).unwrap();
        assert_eq!(d.defaults.track_width_nm, Some(150_000));
        assert_eq!(d.classes["USB"].clearance_nm, Some(200_000));
        assert_eq!(d.classes["USB"].pair.unwrap().gap_nm, Some(150_000));
        assert_eq!(d.hole_min, Some(300_000));
        let dropped: Vec<&str> = notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportRuleDropped)
            .filter_map(|n| n.0.error.details["item"].as_str())
            .collect();
        assert_eq!(dropped, ["inner", "area", "thermal"]);
        let merged = over(
            &RuleSet {
                clearance_nm: Some(1),
                track_width_nm: Some(2),
                ..RuleSet::default()
            },
            &d.defaults,
        );
        assert_eq!(
            (merged.clearance_nm, merged.track_width_nm),
            (Some(1), Some(150_000))
        );
    }

    #[test]
    fn over_carries_via_in_pad() {
        use crate::board::rules::ViaInPad;
        let a = RuleSet {
            via_in_pad: Some(ViaInPad::Allowed),
            ..RuleSet::default()
        };
        let b = RuleSet {
            via_in_pad: Some(ViaInPad::Forbidden),
            ..RuleSet::default()
        };
        assert_eq!(over(&a, &b).via_in_pad, Some(ViaInPad::Forbidden));
        assert_eq!(
            over(&a, &RuleSet::default()).via_in_pad,
            Some(ViaInPad::Allowed)
        );
    }
}
