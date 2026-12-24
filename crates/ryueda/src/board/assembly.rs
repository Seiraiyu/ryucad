//! The package's assembly files (design 732): the design's BOM as `bom`
//! writes it, pick and place, and both in the preset's assembly form.
//! The position is the footprint's origin (the placement's `at`) and the
//! rotation the placement's, counterclockwise; a form's file adds the
//! part's measured correction for that form (ryueda 23.F, #1608), and
//! ryueda's own file never does.

use super::load::BoardFiles;
use super::occ::Occ;
use super::preset::AssemblyForm;
use crate::coord::degrees;
use crate::footprint::Flag;
use crate::netlist::{Netlist, Occurrence};
use crate::pdm::bom::{designator_key, lines_of, with_properties};
use crate::project::Project;
use crate::session::Session;
use ryu_gerber::mm;
use ryupdm::lines::Line;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// One placed, populated occurrence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub designator: String,
    pub value: String,
    pub footprint: String,
    pub at: [i64; 2],
    pub rotation_mdeg: i64,
    /// The part is on the bottom.
    pub bottom: bool,
    /// Its assembly corrections by form: its footprint's, overridden by
    /// its library component's (ryueda 23.F, #1608).
    pub corrections: BTreeMap<String, i64>,
}

/// Corrections measured in a fabricator's own viewer (ryueda 23.F,
/// #1608): `(form, KiCad footprint, mdeg, probe, date)`, each probe a
/// path under `crates/ryueda/tests/data/jlc/`. Nothing applies them: a
/// footprint carries one only when written (`footprint edit … {"op":
/// "set", "assembly": "jlc", "rotation": "270deg"}`), as the test
/// fixtures' do, and the ryueda-board skill lists them (question 2436).
pub const MEASURED: &[(&str, &str, i64, &str, &str)] = &[
    (
        "jlc",
        "Package_TO_SOT_SMD:SOT-23-5",
        270_000,
        "viewer-2026-12-15/RESULT.md",
        "2026-12-15",
    ),
    (
        "jlc",
        "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
        270_000,
        "viewer-2026-12-15/RESULT.md",
        "2026-12-15",
    ),
    (
        "jlc",
        "LED_SMD:LED_0603_1608Metric",
        0,
        "viewer-2026-12-15/RESULT.md",
        "2026-12-15",
    ),
];

/// The measured correction of KiCad footprint `kicad` (`Lib:Name`) for
/// `form`, if one was measured.
pub fn measured(form: &str, kicad: &str) -> Option<i64> {
    MEASURED
        .iter()
        .find(|(f, k, ..)| *f == form && *k == kicad)
        .map(|(_, _, mdeg, ..)| *mdeg)
}

/// The footprint's ID, as the BOM's `footprint` column writes it.
fn footprint_id(o: &Occ) -> String {
    o.footprint_ref
        .as_deref()
        .map(|f| f.rsplit('/').next().unwrap_or(f))
        .unwrap_or_default()
        .to_owned()
}

/// The rows of every placed, populated occurrence with a footprint,
/// sorted by designator, and those left out with why (`dnp`,
/// `exclude_from_pos`, `jumper`: a solder jumper is copper, ryueda 16.E;
/// `unplaced`, `footprint_unreadable`).
pub fn rows(occs: &[Occ], b: &BoardFiles) -> (Vec<Row>, Vec<Value>) {
    let mut rows = Vec::new();
    let mut left: Vec<(String, Value)> = Vec::new();
    let mut leave = |o: &Occ, why: &str| {
        left.push((
            o.label().to_owned(),
            json!({"occurrence": o.reference, "designator": o.label(), "why": why}),
        ));
    };
    for o in occs {
        let Some(f) = o.footprint else {
            if o.footprint_ref.is_some() {
                leave(o, "footprint_unreadable");
            }
            continue;
        };
        if o.dnp {
            leave(o, "dnp");
            continue;
        }
        if f.flags.contains(&Flag::ExcludeFromPos) {
            leave(o, "exclude_from_pos");
            continue;
        }
        if o.jumper_kind == Some(crate::libcomp::JumperKind::Solder) {
            leave(o, "jumper");
            continue;
        }
        match b
            .placements
            .get(&o.reference)
            .and_then(|p| p.item.as_ref().ok())
        {
            None => leave(o, "unplaced"),
            Some(p) => rows.push(Row {
                corrections: {
                    let mut c = f.assembly.rotation_mdeg.clone();
                    c.extend(o.assembly.iter().map(|(k, v)| (k.clone(), *v)));
                    c
                },
                designator: o.label().to_owned(),
                value: o.value.clone().unwrap_or_default(),
                footprint: footprint_id(o),
                at: p.at,
                rotation_mdeg: i64::from(ryu_board::geom::Mdeg::new(p.rotation_mdeg).get()),
                bottom: !p.side.is_top(),
            }),
        }
    }
    rows.sort_by_cached_key(|r| designator_key(&r.designator));
    left.sort_by_cached_key(|l| designator_key(&l.0));
    (rows, left.into_iter().map(|(_, v)| v).collect())
}

/// One CSV field (RFC 4180).
fn field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

fn csv_line(out: &mut String, cells: &[String]) {
    let cells: Vec<String> = cells.iter().map(|c| field(c)).collect();
    out.push_str(&cells.join(","));
    out.push('\n');
}

/// `<board>-pos.csv`.
pub fn pos_csv(rows: &[Row]) -> String {
    let mut out = String::from("Designator,Value,Footprint,X,Y,Rotation,Side\n");
    for r in rows {
        csv_line(
            &mut out,
            &[
                r.designator.clone(),
                r.value.clone(),
                r.footprint.clone(),
                mm(r.at[0]),
                mm(r.at[1]),
                degrees(r.rotation_mdeg),
                if r.bottom { "bottom" } else { "top" }.to_owned(),
            ],
        );
    }
    out
}

/// The rotation form `f` writes for `r`: the placement's, through the
/// form's bottom rule on the bottom, plus the part's correction for the
/// form, modulo a turn (#1608's two measured rules: `placed + c` on top,
/// `c - placed` on JLC's mirrored bottom).
pub fn form_rotation(r: &Row, f: &AssemblyForm) -> i64 {
    let placed = if r.bottom {
        f.bottom_rotation.apply(r.rotation_mdeg)
    } else {
        r.rotation_mdeg
    };
    let c = r.corrections.get(f.name.as_ref()).copied().unwrap_or(0);
    (placed + c).rem_euclid(360_000)
}

/// The pick and place file in the preset's assembly form.
pub fn pos_form(rows: &[Row], f: &AssemblyForm) -> String {
    let mut out = String::new();
    csv_line(
        &mut out,
        &f.pos.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
    );
    for r in rows {
        csv_line(
            &mut out,
            &[
                r.designator.clone(),
                format!("{}{}", mm(r.at[0]), f.length_suffix),
                format!("{}{}", mm(r.at[1]), f.length_suffix),
                if r.bottom { &f.bottom } else { &f.top }.to_string(),
                degrees(form_rotation(r, f)),
            ],
        );
    }
    out
}

/// The design's BOM lines, as `bom` gives them for the working files.
pub fn bom_lines(session: &Session, p: &Project, n: &Netlist) -> Vec<Line> {
    let all: Vec<&Occurrence> = n.occurrences.iter().collect();
    let mut lines = lines_of(p, &all, 1);
    with_properties(session, p, None, &mut lines);
    lines
}

/// The supplier's part number among a line's offers
/// (`Supplier=SKU;…`), the supplier compared ignoring case and spaces.
pub fn sku(offers: &str, supplier: &str) -> String {
    offers
        .split(';')
        .filter_map(|o| o.split_once('='))
        .find(|(s, _)| s.trim().eq_ignore_ascii_case(supplier.trim()))
        .map(|(_, k)| k.trim().to_owned())
        .unwrap_or_default()
}

/// The BOM in the preset's assembly form: a row per line with a
/// populated designator.
pub fn bom_form(lines: &[Line], f: &AssemblyForm) -> String {
    let col = |l: &Line, c: &str| l.columns.get(c).cloned().unwrap_or_default();
    let mut out = String::new();
    csv_line(
        &mut out,
        &f.bom.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
    );
    for l in lines {
        let refdes = col(l, "refdes");
        if refdes.is_empty() {
            continue;
        }
        csv_line(
            &mut out,
            &[
                col(l, "value"),
                refdes,
                col(l, "footprint"),
                sku(&col(l, "offers"), &f.supplier),
            ],
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::preset::JLC_2L;

    fn bottom_row(r: i64) -> Row {
        Row {
            designator: "U1".into(),
            value: "v".into(),
            footprint: "f".into(),
            at: [0, 0],
            rotation_mdeg: r,
            bottom: true,
            corrections: BTreeMap::new(),
        }
    }

    /// #1608's table (crates/ryueda/tests/data/jlc/viewer-2026-12-15/
    /// RESULT.md): the SOT-23-5 regulators U1-U4 on top and U5-U8 on the
    /// bottom at 0, 90, 180 and 270, each written as JLC's viewer needed
    /// it once the footprint carries its 270 correction.
    #[test]
    fn jlcs_cpl_takes_the_sot23_5_correction_on_both_sides() {
        let f = crate::board::preset::JLC_ASSEMBLY;
        let rows: Vec<Row> = (0..8)
            .map(|i| Row {
                designator: format!("U{}", i + 1),
                bottom: i >= 4,
                corrections: BTreeMap::from([("jlc".to_owned(), 270_000)]),
                ..bottom_row((i % 4) * 90_000)
            })
            .collect();
        let t = pos_form(&rows, &f);
        let written: Vec<&str> = t
            .lines()
            .skip(1)
            .map(|l| l.rsplit(',').next().unwrap())
            .collect();
        assert_eq!(
            written,
            ["270", "0", "90", "180", "270", "180", "90", "0"],
            "{t}"
        );
        // Another form's correction isn't this one's.
        let other = Row {
            corrections: BTreeMap::from([("pnp".to_owned(), 90_000)]),
            bottom: false,
            ..bottom_row(90_000)
        };
        assert!(pos_form(std::slice::from_ref(&other), &f).ends_with(",Top,90\n"));
        // ryueda's own file never takes one.
        assert!(pos_csv(&rows).lines().nth(1).unwrap().ends_with(",0,top"));
    }

    #[test]
    fn a_footprint_without_a_correction_exports_as_before() {
        let f = crate::board::preset::JLC_ASSEMBLY;
        for (r, bottom, want) in [(90_000, false, "90"), (90_000, true, "270")] {
            let row = Row {
                bottom,
                ..bottom_row(r)
            };
            assert!(pos_form(&[row], &f).ends_with(&format!(",{want}\n")));
        }
    }

    /// Every measured correction is a quarter turn of a known form, its
    /// probe is in the repository, and its date is the probe's.
    #[test]
    fn every_measured_correction_has_its_probe() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/jlc");
        for (form, kicad, mdeg, probe, date) in MEASURED {
            assert!(
                crate::board::preset::ALL
                    .iter()
                    .any(|p| p.assembly.as_ref().is_some_and(|a| a.name == *form)),
                "{form}"
            );
            assert!(mdeg % 90_000 == 0 && (0..360_000).contains(mdeg), "{kicad}");
            assert!(data.join(probe).exists(), "{probe}");
            assert_eq!(Some(*date), crate::board::preset::bottom_verified(form));
            assert_eq!(measured(form, kicad), Some(*mdeg));
        }
    }

    #[test]
    fn the_identity_writes_the_placements_rotation() {
        let mut f = crate::board::preset::JLC_ASSEMBLY;
        f.bottom_rotation = crate::board::preset::BottomRotation::default();
        assert!(pos_form(&[bottom_row(90_000)], &f).ends_with(",Bottom,90\n"));
    }

    #[test]
    fn jlcs_bottom_rotation_is_what_its_viewer_showed() {
        let f = crate::board::preset::JLC_ASSEMBLY;
        // From crates/ryueda/tests/data/jlc/viewer-2026-12-15/RESULT.md:
        // D5 to D8, the 0603 LEDs, whose model needs no turn of its own.
        for (placed, written) in [(0, "0"), (90_000, "270"), (180_000, "180"), (270_000, "90")] {
            let t = pos_form(&[bottom_row(placed)], &f);
            assert!(
                t.ends_with(&format!(",Bottom,{written}\n")),
                "{placed}: {t}"
            );
        }
        assert_eq!(
            crate::board::preset::bottom_verified("jlc"),
            Some("2026-12-15")
        );
    }

    #[test]
    fn a_mirrored_bottom_turns_the_other_way_from_its_offset() {
        use crate::board::preset::BottomRotation;
        let mut f = crate::board::preset::JLC_ASSEMBLY;
        f.bottom_rotation = BottomRotation {
            mirror: true,
            offset_mdeg: 180_000,
        };
        for (r, want) in [
            (0, "180"),
            (90_000, "90"),
            (180_000, "0"),
            (270_000, "270"),
            (45_500, "134.5"),
        ] {
            let t = pos_form(&[bottom_row(r)], &f);
            assert!(t.ends_with(&format!(",Bottom,{want}\n")), "{r}: {t}");
        }
        let top = Row {
            bottom: false,
            ..bottom_row(90_000)
        };
        assert!(
            pos_form(&[top], &f).ends_with(",Top,90\n"),
            "top is never turned"
        );
    }

    #[test]
    fn the_identity_isnt_written_into_the_preset() {
        let mut f = crate::board::preset::JLC_ASSEMBLY;
        f.bottom_rotation = crate::board::preset::BottomRotation::default();
        let v = serde_json::to_value(&f).unwrap();
        assert!(v.get("bottom_rotation").is_none(), "{v}");
        let v = serde_json::to_value(crate::board::preset::JLC_ASSEMBLY).unwrap();
        assert_eq!(
            v["bottom_rotation"],
            serde_json::json!({"mirror": true, "offset_mdeg": 0}),
            "{v}"
        );
    }

    fn row(d: &str, x: i64, rot: i64) -> Row {
        Row {
            designator: d.into(),
            value: "10k".into(),
            footprint: "R_0402".into(),
            at: [x, -2_500_000],
            rotation_mdeg: rot,
            bottom: false,
            corrections: BTreeMap::new(),
        }
    }

    #[test]
    fn pick_and_place_writes_millimetres_and_degrees() {
        let rows = vec![
            row("R2", 1_500_000, 90_000),
            row("R10", 0, 45_500),
            Row {
                bottom: true,
                ..row("R11", 2_000_000, 90_000)
            },
        ];
        assert_eq!(
            pos_csv(&rows),
            "Designator,Value,Footprint,X,Y,Rotation,Side\n\
             R2,10k,R_0402,1.5,-2.5,90,top\n\
             R10,10k,R_0402,0.0,-2.5,45.5,top\n\
             R11,10k,R_0402,2.0,-2.5,90,bottom\n"
        );
        let f = JLC_2L.assembly.clone().unwrap();
        let text = pos_form(&rows, &f);
        let head = f.pos.join(",");
        assert!(text.starts_with(&format!("{head}\n")), "{text}");
        assert!(
            text.contains(&format!(
                "R2,1.5{s},-2.5{s},{t},90\n",
                s = f.length_suffix,
                t = f.top
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                // JLC negates a bottom part's rotation (#999).
                "R11,2.0{s},-2.5{s},{b},270\n",
                s = f.length_suffix,
                b = f.bottom
            )),
            "{text}"
        );
    }

    #[test]
    fn the_form_bom_takes_the_suppliers_part_number() {
        let f = JLC_2L.assembly.clone().unwrap();
        let mut cols = std::collections::BTreeMap::new();
        cols.insert("value".to_owned(), "10k".to_owned());
        cols.insert("refdes".to_owned(), "R1,R2".to_owned());
        cols.insert("footprint".to_owned(), "R_0402".to_owned());
        cols.insert(
            "offers".to_owned(),
            format!("Mouser=m1; {} =C25744", f.supplier.to_lowercase()),
        );
        let line = ryupdm::lines::Line {
            key: "k".into(),
            part: "self/r".into(),
            project: None,
            revision: "working".into(),
            quantity: 2,
            properties: Default::default(),
            defaulted: vec![],
            columns: cols.clone(),
        };
        let mut dnp_only = line.clone();
        dnp_only.columns.insert("refdes".into(), String::new());
        let text = bom_form(&[line, dnp_only], &f);
        assert_eq!(
            text,
            format!("{}\n10k,\"R1,R2\",R_0402,C25744\n", f.bom.join(","))
        );
        assert_eq!(sku("", "x"), "");
    }

    /// #1474: a part tagged `dnp` is left out of pick and place, saying why.
    #[test]
    fn a_part_tagged_dnp_is_left_out_of_pick_and_place() {
        let (dir, placed, id) = crate::board::shapes::tests::placed();
        let mut p = crate::netlist::tests::tag(dir.path(), "r1", "dnp");
        // placed() holds its board in memory, not on disk.
        p.boards = placed.boards;
        let b = &p.boards[&id];
        let design = &b.board.item.as_ref().unwrap().design;
        let (_, occs) = crate::board::occ::occurrences(&p, design).unwrap();
        let (rows, left) = rows(&occs, b);
        assert!(rows.iter().all(|r| r.designator != "R1"), "{rows:?}");
        assert!(
            left.iter()
                .any(|l| l["designator"] == "R1" && l["why"] == "dnp"),
            "{left:?}"
        );
    }

    /// ryueda 16.E: a solder jumper is copper, left out saying why; a
    /// header's shunt and a wire link are parts, placed.
    #[test]
    fn solder_jumpers_are_left_out_of_pick_and_place() {
        use crate::libcomp::JumperKind;
        let (_dir, p, id) = crate::board::shapes::tests::placed();
        let b = &p.boards[&id];
        let design = &b.board.item.as_ref().unwrap().design;
        let (_, mut occs) = crate::board::occ::occurrences(&p, design).unwrap();
        let (before, _) = rows(&occs, b);
        assert!(before.len() >= 2, "{before:?}");
        let (a, h) = (before[0].designator.clone(), before[1].designator.clone());
        for o in occs.iter_mut() {
            if o.label() == a {
                o.jumper_kind = Some(JumperKind::Solder);
            } else if o.label() == h {
                o.jumper_kind = Some(JumperKind::Header);
            }
        }
        let (rows, left) = rows(&occs, b);
        assert!(rows.iter().all(|r| r.designator != a), "{rows:?}");
        assert!(
            rows.iter().any(|r| r.designator == h),
            "a header jumper's shunt is placed"
        );
        assert!(
            left.iter()
                .any(|l| l["designator"] == a.as_str() && l["why"] == "jumper"),
            "{left:?}"
        );
    }

    #[test]
    fn placed_populated_occurrences_are_rows_and_the_rest_left_out() {
        let (_dir, p, id) = crate::board::shapes::tests::placed();
        let b = &p.boards[&id];
        let design = &b.board.item.as_ref().unwrap().design;
        let (_, occs) = crate::board::occ::occurrences(&p, design).unwrap();
        let (rows, left) = rows(&occs, b);
        let with_footprint = occs.iter().filter(|o| o.footprint.is_some()).count();
        assert_eq!(rows.len() + left.len(), with_footprint, "{left:?}");
        let mut sorted = rows.clone();
        sorted.sort_by_cached_key(|r| designator_key(&r.designator));
        assert_eq!(rows, sorted);
    }
}
