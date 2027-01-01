//! A KiCad board's stackup, rules and fab preset in ryueda's terms. The
//! rules are the project's `Default` class (the board's defaults, the
//! larger of it and the design minimum where both say) and each other
//! class (what differs from `Default`). The preset copies JLC's for the
//! board's copper count with every floor lowered to the least of its
//! own, KiCad's stated minimum and every value the import writes: no
//! imported rule is refused as below it, and DRC judges the copper
//! against what the project asked for.

use super::pcb::{Pcb, StackItem};
use super::project::{ProjectFile, mm_value};
use crate::board::preset::{Preset, base_for};
use crate::board::rules::{PairRule, RuleSet, ViaRule};
use crate::board::stackup::{StackLayer, Stackup};
use crate::error::Code;
use crate::import::model::Note;
use std::collections::BTreeMap;

fn dielectric(items: &[&StackItem]) -> StackLayer {
    let thickness: i64 = items.iter().map(|i| i.thickness.unwrap_or(0)).sum();
    // Several sublayers are one dielectric: their permittivity and loss
    // weighted by thickness.
    let weighted = |f: fn(&StackItem) -> Option<i64>| -> Option<i64> {
        if thickness <= 0 || items.iter().any(|i| f(i).is_none()) {
            return None;
        }
        let sum: i128 = items
            .iter()
            .map(|i| i128::from(f(i).unwrap_or(0)) * i128::from(i.thickness.unwrap_or(0)))
            .sum();
        Some(((sum + i128::from(thickness) / 2) / i128::from(thickness)) as i64)
    };
    StackLayer::Dielectric {
        thickness_nm: thickness,
        form: None,
        material: items.first().and_then(|i| i.material.clone()),
        er_ppm: weighted(|i| i.epsilon_r),
        loss_ppm: weighted(|i| i.loss_tangent),
        er_at_hz: None,
    }
}

/// The board's stackup: its copper and dielectric layers, sublayers of a
/// dielectric one; for a board with inner layers and none, copper of
/// 35 µm and even dielectrics making up its thickness (noted).
pub fn stackup(b: &Pcb, notes: &mut Vec<Note>, source: &str) -> Option<Stackup> {
    if !b.stackup.is_empty() {
        let mut layers = Vec::new();
        let mut run: Vec<StackItem> = Vec::new();
        for it in &b.stackup {
            if it.kind == "copper" {
                if !run.is_empty() {
                    let refs: Vec<&StackItem> = run.iter().collect();
                    layers.push(dielectric(&refs));
                    run.clear();
                }
                layers.push(StackLayer::copper(it.thickness.unwrap_or(35_000)));
            } else if matches!(it.kind.as_str(), "core" | "prepreg")
                || it.name.starts_with("dielectric")
            {
                run.push(it.clone());
                run.extend(it.sublayers.iter().cloned());
            }
        }
        let s = Stackup {
            layers,
            ..Default::default()
        };
        if crate::board::stackup::judge(&s).is_empty() {
            return Some(s);
        }
    }
    let n = b.copper.len();
    if n <= 2 {
        return None;
    }
    let total = b.thickness.unwrap_or(1_600_000);
    let d = ((total - 35_000 * n as i64) / (n as i64 - 1)).max(1);
    let mut layers = Vec::new();
    for i in 0..n {
        if i > 0 {
            layers.push(StackLayer::Dielectric {
                thickness_nm: d,
                form: None,
                material: None,
                er_ppm: None,
                loss_ppm: None,
                er_at_hz: None,
            });
        }
        layers.push(StackLayer::copper(35_000));
    }
    notes.push(
        Note::warning(
            Code::ImportStackupGuessed,
            source,
            "stackup",
            "inner layers and no stackup: an even one is given",
        )
        .with("copper", n),
    );
    Some(Stackup {
        layers,
        ..Default::default()
    })
}

fn class_rules(values: &BTreeMap<String, i64>) -> RuleSet {
    let get = |k: &str| values.get(k).copied();
    RuleSet {
        clearance_nm: get("clearance"),
        track_width_nm: get("track_width"),
        via: match (get("via_drill"), get("via_diameter")) {
            (Some(drill_nm), Some(diameter_nm)) => Some(ViaRule {
                drill_nm,
                diameter_nm,
            }),
            _ => None,
        },
        pair: match (get("diff_pair_gap"), get("diff_pair_width")) {
            (None, None) => None,
            (gap_nm, width_nm) => Some(PairRule {
                gap_nm,
                width_nm,
                ..PairRule::default()
            }),
        },
        ..RuleSet::default()
    }
}

/// A design setting's minimum, when it states one above 0.
fn minimum(pf: Option<&ProjectFile>, key: &str) -> Option<i64> {
    pf.and_then(|p| mm_value(&p.design_settings["rules"][key]))
        .filter(|v| *v > 0)
}

/// KiCad's least track width (`min_track_width`), if the project gives one.
pub fn min_track_width(pf: Option<&ProjectFile>) -> Option<i64> {
    minimum(pf, "min_track_width")
}

/// KiCad's least hole and its vias' least ring, 0 for one the project
/// doesn't give.
pub fn least_hole(pf: Option<&ProjectFile>) -> (i64, i64) {
    let of = |k: &str| minimum(pf, k).unwrap_or(0);
    (of("min_through_hole_diameter"), of("min_via_annular_width"))
}

/// The project's own least sizes stricter than its preset's, where no
/// custom rule for the whole board asks that size: KiCad's custom rule
/// stands over them, looser or stricter, and one that only prefers (`opt`)
/// asks none (#2506, kicad-cli 9.0.8's findings).
pub fn own_leasts(pf: Option<&ProjectFile>, base: &Preset, custom: &mut super::dru::Applied) {
    for (key, floor, of) in [
        (
            "min_through_hole_diameter",
            base.drill_min_nm,
            &mut custom.hole_min,
        ),
        (
            "min_via_diameter",
            base.via_diameter_min_nm,
            &mut custom.via_min,
        ),
        (
            "min_via_annular_width",
            base.via_annular_ring_min_nm,
            &mut custom.ring_min,
        ),
    ] {
        if of.is_none() {
            *of = minimum(pf, key)
                .filter(|m| *m > floor)
                .map(|nm| super::dru::Least {
                    nm,
                    rule: key.to_owned(),
                    project: true,
                });
        }
    }
}

/// The project's least clearance, which its pairs' gaps keep too.
pub fn min_clearance(pf: Option<&ProjectFile>) -> Option<i64> {
    minimum(pf, "min_clearance")
}

/// The project's least microvia drill.
pub fn min_microvia_drill(pf: Option<&ProjectFile>) -> Option<i64> {
    minimum(pf, "min_microvia_drill")
}

/// A design rule's value as the project gives it, zero included.
fn setting(pf: Option<&ProjectFile>, key: &str) -> Option<i64> {
    pf.and_then(|p| mm_value(&p.design_settings["rules"][key]))
        .filter(|v| *v >= 0)
}

/// The board's default rules and each class's (by its name).
pub fn rules(pf: Option<&ProjectFile>) -> (RuleSet, BTreeMap<String, RuleSet>) {
    let Some(p) = pf else {
        return (RuleSet::default(), BTreeMap::new());
    };
    let default = p
        .classes
        .iter()
        .find(|c| c.name == "Default")
        .map(|c| class_rules(&c.values))
        .unwrap_or_default();
    let mut d = default.clone();
    d.clearance_nm = match (d.clearance_nm, minimum(pf, "min_clearance")) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    d.hole_clearance_nm = minimum(pf, "min_hole_clearance");
    d.edge_clearance_nm = minimum(pf, "min_copper_edge_clearance");
    let mut classes = BTreeMap::new();
    let least = minimum(pf, "min_clearance").unwrap_or(0);
    for c in &p.classes {
        if c.name == "Default" {
            continue;
        }
        let r = class_rules(&c.values);
        let differ = RuleSet {
            // The project's least holds a class's own up.
            clearance_nm: r
                .clearance_nm
                .filter(|v| Some(*v) != default.clearance_nm)
                .map(|v| v.max(least))
                .filter(|v| Some(*v) != d.clearance_nm),
            track_width_nm: r
                .track_width_nm
                .filter(|v| Some(*v) != default.track_width_nm),
            via: r.via.filter(|v| Some(*v) != default.via),
            pair: r.pair.filter(|v| Some(*v) != default.pair),
            ..RuleSet::default()
        };
        if !differ.is_empty() {
            classes.insert(c.name.clone(), differ);
        }
    }
    (d, classes)
}

/// Every length the import writes that a floor judges: clearances (gaps
/// included), widths, and vias.
#[derive(Default)]
pub struct Written {
    pub clearances: Vec<i64>,
    pub widths: Vec<i64>,
    pub vias: Vec<ViaRule>,
    /// Every other drill written (pads' and holes'), for the preset's
    /// largest.
    pub drills: Vec<i64>,
}

impl Written {
    pub fn of_rules(&mut self, r: &RuleSet) {
        self.clearances.extend(r.clearance_nm);
        self.widths.extend(r.track_width_nm);
        self.vias.extend(r.via);
        if let Some(p) = r.pair {
            self.clearances.extend(p.gap_nm);
            self.widths.extend(p.width_nm);
        }
        for p in r.layers.values().filter_map(|l| l.pair) {
            self.clearances.extend(p.gap_nm);
        }
    }
}

/// JLC's preset for the board's copper count.
pub fn base(b: &Pcb, stackup: Option<&Stackup>) -> Preset {
    base_for(stackup.map_or(b.copper.len().max(2), Stackup::copper))
}

/// The board's preset: JLC's for its copper count, each floor the least
/// of JLC's, KiCad's stated minimum and what the import writes. A stricter
/// minimum is a rule's ([`rules`], [`own_leasts`]), or the holes' spacing,
/// which no rule of ryueda's holds: `spacing` says no custom rule asks it.
pub fn preset(
    b: &Pcb,
    pf: Option<&ProjectFile>,
    stackup: Option<&Stackup>,
    w: &Written,
    spacing: bool,
) -> Preset {
    let mut p = base(b, stackup);
    let least = |base: i64, keys: &[&str], more: &mut dyn Iterator<Item = i64>| -> i64 {
        let mut v = base;
        for k in keys {
            if let Some(m) = minimum(pf, k) {
                v = v.min(m);
            }
        }
        for m in more {
            if m > 0 {
                v = v.min(m);
            }
        }
        v
    };
    p.clearance_nm = least(
        p.clearance_nm,
        &["min_clearance"],
        &mut w.clearances.iter().copied(),
    );
    p.track_width_min_nm = least(
        p.track_width_min_nm,
        &["min_track_width"],
        &mut w.widths.iter().copied(),
    );
    p.drill_min_nm = least(
        p.drill_min_nm,
        &["min_through_hole_diameter", "min_microvia_drill"],
        &mut w.vias.iter().map(|v| v.drill_nm),
    );
    p.drill_max_nm = w
        .vias
        .iter()
        .map(|v| v.drill_nm)
        .chain(w.drills.iter().copied())
        .fold(p.drill_max_nm, i64::max);
    p.via_diameter_min_nm = least(
        p.via_diameter_min_nm,
        &["min_via_diameter", "min_microvia_diameter"],
        &mut w.vias.iter().map(|v| v.diameter_nm),
    );
    let ring = least(
        p.via_annular_ring_min_nm,
        &["min_via_annular_width"],
        &mut w.vias.iter().map(|v| (v.diameter_nm - v.drill_nm) / 2),
    );
    p.via_annular_ring_min_nm = ring;
    p.annular_ring_min_nm = least(
        p.annular_ring_min_nm,
        &["min_via_annular_width"],
        &mut std::iter::empty(),
    );
    let apart = least(
        p.hole_spacing_nm,
        &["min_hole_to_hole"],
        &mut std::iter::empty(),
    );
    p.hole_spacing_nm = apart;
    p.via_hole_spacing_nm = least(
        p.via_hole_spacing_nm,
        &["min_hole_to_hole"],
        &mut std::iter::empty(),
    );
    if let Some(m) = minimum(pf, "min_hole_to_hole").filter(|_| spacing) {
        p.hole_spacing_nm = m;
        p.via_hole_spacing_nm = m;
    }
    p.edge_clearance_nm = least(
        p.edge_clearance_nm,
        &["min_copper_edge_clearance"],
        &mut std::iter::empty(),
    );
    for c in [
        &mut p.via_hole_clearance_nm,
        &mut p.pth_hole_clearance_nm,
        &mut p.npth_hole_clearance_nm,
    ] {
        *c = least(*c, &["min_hole_clearance"], &mut std::iter::empty());
    }
    p.inner_via_hole_clearance_nm = p
        .inner_via_hole_clearance_nm
        .map(|v| v.min(p.via_hole_clearance_nm));
    p.inner_pth_hole_clearance_nm = p
        .inner_pth_hole_clearance_nm
        .map(|v| v.min(p.pth_hole_clearance_nm));
    p.mask_expansion_nm = b.pad_to_mask.unwrap_or(0);
    // KiCad's own setting, taken as it is (0 is "no rule"), not a floor.
    if let Some(v) = setting(pf, "solder_mask_to_copper_clearance") {
        p.mask_trace_clearance_nm = v;
    }
    p.paste_margin_nm = b.pad_to_paste.unwrap_or(0);
    // ryueda 16.B: KiCad's silk figures, as imports carry their rules.
    // Its silk clearance is a setting (0 is "touching only"); its text
    // minimums are floors (absent: not judged).
    p.silk_to_mask_nm = Some(setting(pf, "min_silk_clearance").unwrap_or(0));
    p.silk_text_height_min_nm = minimum(pf, "min_text_height");
    p.silk_stroke_min_nm = minimum(pf, "min_text_thickness");
    if let Some(t) = b.thickness {
        p.board_thickness_nm = t;
    }
    if let Some(StackLayer::Copper { thickness_nm, .. }) = stackup.and_then(|s| s.layers.first()) {
        p.copper_thickness_nm = *thickness_nm;
    }
    p.blind_vias = p.blind_vias
        || b.vias
            .iter()
            .any(|v| v.kind.is_some() || v.layers != ("F.Cu".into(), "B.Cu".into()));
    p.stackup = stackup.cloned();
    p.assembly = None;
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad::pcb;

    fn board(extra: &str) -> Pcb {
        pcb::read(&format!(
            r#"(kicad_pcb (version 20241229) (general (thickness 1.6))
              (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)) {extra})"#
        ))
        .unwrap()
        .0
    }

    #[test]
    fn kicads_silk_clearance_and_text_minimums_become_the_presets() {
        let b = board("");
        let pf = super::super::project::read(
            r#"{"board": {"design_settings": {"rules": {"min_silk_clearance": 0.05, "min_text_height": 0.8, "min_text_thickness": 0.12}}}}"#,
        )
        .unwrap();
        let p = preset(&b, Some(&pf), None, &Written::default(), true);
        assert_eq!(p.silk_to_mask_nm, Some(50_000));
        assert_eq!(p.silk_text_height_min_nm, Some(800_000));
        assert_eq!(p.silk_stroke_min_nm, Some(120_000));
        // Unsaid: KiCad's own defaults are no silk rule, so none is judged
        // but silk touching an opening (0).
        let p = preset(&b, None, None, &Written::default(), true);
        assert_eq!(p.silk_to_mask_nm, Some(0));
        assert_eq!(p.silk_text_height_min_nm, None);
        assert_eq!(p.silk_stroke_min_nm, None);
    }

    #[test]
    fn a_stackup_reads_and_sublayers_join() {
        let b = board(
            r#"(setup (stackup
              (layer "F.Cu" (type "copper") (thickness 0.035))
              (layer "dielectric 1" (type "prepreg") (thickness 0.2) (material "FR4") (epsilon_r 4.4) (loss_tangent 0.02))
              (layer "In1.Cu" (type "copper") (thickness 0.0175))
              (layer "dielectric 2" (type "core") (thickness 0.4) (material "FR4") (epsilon_r 4.6) (loss_tangent 0.02)
                addsublayer (thickness 0.4) (material "FR4") (epsilon_r 4.8) (loss_tangent 0.02))
              (layer "In2.Cu" (type "copper") (thickness 0.0175))
              (layer "dielectric 3" (type "prepreg") (thickness 0.2) (material "FR4") (epsilon_r 4.4) (loss_tangent 0.02))
              (layer "B.Cu" (type "copper") (thickness 0.035))))"#,
        );
        let mut notes = Vec::new();
        let s = stackup(&b, &mut notes, "b.kicad_pcb").unwrap();
        assert_eq!(s.copper(), 4);
        assert_eq!(s.layers.len(), 7);
        match &s.layers[3] {
            StackLayer::Dielectric {
                thickness_nm,
                er_ppm,
                ..
            } => assert_eq!((*thickness_nm, *er_ppm), (800_000, Some(4_700_000))),
            _ => panic!("a dielectric"),
        }
        assert!(notes.is_empty());
    }

    #[test]
    fn no_stackup_on_four_layers_is_even_and_noted() {
        let mut notes = Vec::new();
        let s = stackup(&board(""), &mut notes, "b.kicad_pcb").unwrap();
        assert_eq!(s.copper(), 4);
        assert!(crate::board::stackup::judge(&s).is_empty());
        assert_eq!(notes[0].0.error.code, Code::ImportStackupGuessed);
    }

    #[test]
    fn rules_and_the_preset_floors() {
        let pf = super::super::project::read(
            r#"{"board": {"design_settings": {"rules": {"min_clearance": 0.1, "min_track_width": 0.09,
                  "min_via_diameter": 0.3, "min_through_hole_diameter": 0.2, "min_hole_clearance": 0.2,
                  "min_copper_edge_clearance": 0.25}}},
                "net_settings": {"classes": [
                  {"name": "Default", "clearance": 0.2, "track_width": 0.25, "via_diameter": 0.6, "via_drill": 0.3},
                  {"name": "USB", "clearance": 0.2, "track_width": 0.3, "via_diameter": 0.6, "via_drill": 0.3,
                   "diff_pair_width": 0.2, "diff_pair_gap": 0.09}]}}"#,
        )
        .unwrap();
        let (d, classes) = rules(Some(&pf));
        assert_eq!(d.clearance_nm, Some(200_000));
        assert_eq!(d.edge_clearance_nm, Some(250_000));
        assert_eq!(classes["USB"].track_width_nm, Some(300_000));
        assert_eq!(classes["USB"].clearance_nm, None, "the same as Default's");
        let mut w = Written::default();
        w.of_rules(&d);
        for r in classes.values() {
            w.of_rules(r);
        }
        let b = board("");
        let p = preset(&b, Some(&pf), None, &w, true);
        assert_eq!(p.clearance_nm, 90_000, "the pair's gap");
        assert_eq!(p.track_width_min_nm, 90_000);
        assert!(p.via_diameter_min_nm <= 300_000);
        // Every rule written is at or above the floors.
    }

    #[test]
    fn the_largest_drill_written_and_the_projects_mask_clearance_bound_the_preset() {
        let b = board("");
        let pf = super::super::project::read(
            r#"{"board": {"design_settings": {"rules": {"solder_mask_to_copper_clearance": 0.0}}}}"#,
        )
        .unwrap();
        let mut w = Written::default();
        w.drills.push(7_200_000);
        let p = preset(&b, Some(&pf), None, &w, true);
        assert_eq!(p.drill_max_nm, 7_200_000);
        assert_eq!(p.mask_trace_clearance_nm, 0);
        let p = preset(&b, None, None, &Written::default(), true);
        assert_eq!(
            p.mask_trace_clearance_nm,
            base_for(4).mask_trace_clearance_nm,
            "unsaid: the base's"
        );
    }
}
