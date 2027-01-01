//! Generated boards (design 732): parts on a grid, tracks between their
//! pads, some by vias, have no findings; each seeded fault gives exactly
//! its finding; one thread and eight alike.

#[path = "support/board_gen.rs"]
mod board_gen;
#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/buck.rs"]
mod buck;
#[path = "support/buck_board.rs"]
mod buck_board;
#[path = "support/buck_parts.rs"]
mod buck_parts;
#[path = "support/draw.rs"]
mod draw;

use board_gen::{Fault, Spec};
use ryueda::board::drc;
use ryueda::error::Code;

fn check(spec: &Spec) -> Vec<drc::Finding> {
    let d = tempfile::tempdir().unwrap();
    board_gen::write(d.path(), spec);
    let p = ryueda::project::Project::load(d.path()).unwrap();
    assert!(p.faults().iter().all(|f| !f.is_error()), "{:?}", p.faults());
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let c = drc::check(&p, &p.boards[&id]).unwrap();
    raised(&c.findings);
    c.findings
}

/// #1746: every finding DRC gives has its code in `drc::RAISES`, the
/// codes a board's severity can set.
fn raised(found: &[drc::Finding]) {
    for f in found {
        assert!(
            drc::RAISES.contains(&f.code) || f.code == Code::WaiverUnused,
            "{:?} isn't in drc::RAISES: add it (#1746)",
            f.code
        );
    }
}

/// The findings' codes, but `drc_connect_off_centre` (ryueda 22.B): a
/// seeded fault's track crossing a pad off its centre warns of that too,
/// which isn't the fault judged here.
fn codes(f: &[drc::Finding]) -> Vec<Code> {
    f.iter()
        .map(|x| x.code)
        .filter(|c| *c != Code::DrcConnectOffCentre)
        .collect()
}

#[test]
fn seeded_boards_are_clean_and_each_fault_is_exactly_its_finding() {
    for seed in 0..12u64 {
        let spec = board_gen::seeded(seed);
        let clean = check(&spec);
        assert!(
            clean.is_empty(),
            "seed {seed}: {:?}",
            &clean[..clean.len().min(5)]
        );
        // A connection within a row, not by vias, and a part off the row's ends and below the last row.
        let n = (0..spec.count() - 1)
            .find(|&n| spec_same_row(&spec, n) && !spec.by_vias(n))
            .unwrap();
        let short = check(&Spec {
            fault: Some(Fault::Short(n)),
            ..spec.clone()
        });
        assert_eq!(codes(&short), [Code::NetShort], "seed {seed}: {short:?}");
        // Row 1, column 1: never a row's end; its neighbour above is part 3 × cols - 2.
        let m = spec.cols + 1;
        if 3 * spec.cols - 2 < spec.count() {
            let over = check(&Spec {
                fault: Some(Fault::Overlap(m)),
                ..spec.clone()
            });
            // The moved part's tracks stay where they were, so they now
            // enter its pads off their axis (ryueda 16.D's smd_entry and
            // smd_to_corner): not the fault judged here.
            let over_codes: Vec<Code> = codes(&over)
                .into_iter()
                .filter(|c| !matches!(c, Code::SmdEntry | Code::SmdToCorner))
                .collect();
            assert_eq!(
                over_codes,
                [Code::DrcCourtyardOverlap],
                "seed {seed}: {over:?}"
            );
        }
        if let Some(v) = (0..spec.count() - 1).find(|&n| spec.by_vias(n)) {
            let shrunk = check(&Spec {
                fault: Some(Fault::ShrunkVia(v)),
                ..spec.clone()
            });
            assert_eq!(
                codes(&shrunk),
                [Code::DrcAnnularRing],
                "seed {seed}: {shrunk:?}"
            );
        }
    }
}

/// `spec`'s board linted, on one thread and on eight alike.
fn linted(spec: &Spec) -> Vec<drc::Finding> {
    use ryueda::board::lint;
    let (_d, p) = load(spec);
    let b = &p.boards[&ryueda::id::Id::parse("main", "board").unwrap()];
    let on = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let c = drc::check(&p, b).unwrap();
                lint::lint(&c, &lint::prefs(&p, b), &lint::Regions::of(&c))
            })
    };
    let (one, eight) = (on(1), on(8));
    assert_eq!(one, eight, "one thread and eight");
    one.findings
}

/// The DRC findings lint prices (ryueda 16.H): each its own finding under
/// lint's code, naming DRC's by its ID, whatever `rules.json` makes DRC's.
#[test]
fn drcs_findings_are_priced_by_lint() {
    use ryueda::board::lint;
    let base = board_gen::seeded(0);
    let planes = Spec {
        layers: 4,
        planes: true,
        cols: 6,
        via_every: 4,
        parts: base.parts.max(12),
        ..base.clone()
    };
    for (spec, fault, from, to) in [
        (
            &base,
            Fault::UnderPart,
            Code::DrcUnderPart,
            Code::PcbUnderPart,
        ),
        (
            &planes,
            Fault::SplitRef(4),
            Code::DrcReferenceSplit,
            Code::PcbSplitCrossing,
        ),
    ] {
        let name = serde_json::to_value(from).unwrap();
        let name = name.as_str().unwrap();
        for off in [false, true] {
            let mut severity = serde_json::Map::new();
            if off {
                severity.insert(name.to_owned(), serde_json::json!("off"));
            }
            let (_d, p) = load(&Spec {
                fault: Some(fault),
                rules: Some(serde_json::json!({"severity": severity})),
                ..spec.clone()
            });
            let b = &p.boards[&ryueda::id::Id::parse("main", "board").unwrap()];
            let c = drc::check(&p, b).unwrap();
            let l = lint::lint(&c, &lint::prefs(&p, b), &lint::Regions::of(&c));
            let mine: Vec<&drc::Finding> = l.findings.iter().filter(|f| f.code == to).collect();
            assert!(!mine.is_empty(), "{fault:?} off {off}: {:?}", l.findings);
            let drcs: Vec<&str> = c
                .findings
                .iter()
                .filter(|f| f.code == from)
                .map(|f| f.id.as_str())
                .collect();
            if off {
                assert!(drcs.is_empty(), "{drcs:?}");
                continue;
            }
            assert_eq!(mine.len(), drcs.len());
            for f in mine {
                assert!(drcs.contains(&f.details["drc"].as_str().unwrap()), "{f:?}");
                assert_eq!(
                    f.details["points"],
                    lint::rule(&lint::name(to)).unwrap().rule.weight
                );
            }
        }
    }
}

/// Each seeded lint fault adds its code's finding to the board's lint, and
/// nothing else (ryueda 16.H).
#[test]
fn lint_faults_give_exactly_their_findings() {
    let mut wrong = Vec::new();
    for seed in 0..8u64 {
        // Parts 5 mm apart: `pcb_rotation_mixed`'s rows reach no further.
        let mut plain = board_gen::seeded(seed);
        plain.pitch.0 = 5 * board_gen::MM;
        // A straight connection in the first row, and a part inside a row.
        let n = (0..plain.cols - 1).find(|&n| plain.straight(n)).unwrap();
        let m = plain.cols + 1;
        let mut base = std::collections::BTreeMap::new();
        for (fault, code) in [
            (Fault::LintRotated(m), Code::PcbRotationMixed),
            (Fault::LintOffGrid(m), Code::PcbOffGrid),
            (Fault::LintRightAngle(n), Code::PcbRightAngle),
            (Fault::LintDesignatorFar(m), Code::PcbDesignatorFar),
            (Fault::LintDetour(n), Code::PcbDetour),
        ] {
            let shown = matches!(fault, Fault::LintDesignatorFar(_));
            let spec = Spec {
                designators: shown,
                ..plain.clone()
            };
            let was = base.entry(shown).or_insert_with(|| linted(&spec));
            let now = linted(&Spec {
                fault: Some(fault),
                ..spec
            });
            let new: Vec<&drc::Finding> = now
                .iter()
                .filter(|f| !was.iter().any(|w| w.id == f.id))
                .collect();
            // The right angles are four corners, each between two tracks of
            // its own, so a finding each.
            let n = if code == Code::PcbRightAngle { 4 } else { 1 };
            let got: Vec<Code> = new.iter().map(|f| f.code).collect();
            if got != vec![code; n] {
                wrong.push(format!("seed {seed} {fault:?}: {new:?}"));
                continue;
            }
            assert!(new[0].details["points"].as_i64().unwrap() > 0);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Spacing faults give exactly their findings (ryueda 16.A): a via 60 µm
/// from its own pad is one `drc_same_net_spacing` (and, since 16.B, one
/// `drc_mask_clearance`), and one on its pad's
/// centre one `drc_via_in_pad` (jlc-2l), on one thread and eight, with and without inert scoped rules; the clean board under
/// those rules is still clean.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards checked")]
fn spacing_faults_give_exactly_their_findings() {
    let on = |spec: &Spec, threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| check(spec))
    };
    for seed in 0..16u64 {
        for scoped in [false, true] {
            let spec = Spec {
                scoped,
                ..board_gen::seeded(seed)
            };
            if scoped {
                let clean = check(&spec);
                assert!(clean.is_empty(), "seed {seed} scoped: {clean:?}");
            }
            let Some(n) = (0..spec.count() - 1).find(|&n| spec.by_vias(n)) else {
                continue;
            };
            // ryueda 16.B (#1567's note): a same-net via 60 µm off its pad
            // is also under the mask rule from the pad's opening.
            for (fault, code, all) in [
                (
                    Fault::ViaAtPad(n),
                    Code::DrcSameNetSpacing,
                    &[Code::DrcMaskClearance, Code::DrcSameNetSpacing][..],
                ),
                (
                    Fault::ViaInPad(n),
                    Code::DrcViaInPad,
                    &[Code::DrcViaInPad][..],
                ),
            ] {
                let spec = Spec {
                    fault: Some(fault),
                    ..spec.clone()
                };
                for threads in [1, 8] {
                    let f = on(&spec, threads);
                    assert_eq!(
                        codes(&f),
                        all,
                        "seed {seed}, scoped {scoped}, {threads} threads: {f:?}"
                    );
                    let e = f.iter().find(|x| x.code == code).unwrap();
                    if code == Code::DrcViaInPad {
                        // The default via (600 µm) is wider than the
                        // generated pad (560 µm): on its centre it is across.
                        assert_eq!(e.details["placement"], "across", "{f:?}");
                    } else {
                        assert_eq!(e.details["distance_nm"], 60_000, "{f:?}");
                    }
                }
            }
        }
    }
}

/// ryueda 16.C: a split under a track, a neck in a plane and starved
/// spokes, each seeded on a four-layer board with planes, give exactly
/// their code beyond the clean board's findings, on one thread and eight.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards checked")]
fn plane_faults_give_exactly_their_findings() {
    let on = |spec: &Spec, threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| check(spec))
    };
    for seed in 0..8u64 {
        // The planes' nets are connections 0 (through vias), 4 (by
        // `in1`) and 8 (by the bottom): six columns and every fourth
        // connection by vias, as the scale board has them.
        let seeded = board_gen::seeded(seed);
        let base = Spec {
            layers: 4,
            planes: true,
            cols: 6,
            via_every: 4,
            parts: seeded.parts.max(12),
            ..seeded
        };
        let clean = check(&base);
        assert!(clean.is_empty(), "seed {seed}: {clean:#?}");
        let mut cases = vec![
            (Fault::Neck, Code::PourNeck),
            (Fault::Starved, Code::PourThermalStarved),
        ];
        // A split is a change of the reference's net (review of 16.C):
        // not connection 0, whose net is `in2`'s plane.
        let n = (1..base.count() - 1)
            .find(|&n| base.by_vias(n) && !base.inner(n))
            .expect("a connection by vias off the inner layers");
        cases.push((Fault::SplitRef(n), Code::DrcReferenceSplit));
        for (fault, code) in cases {
            let spec = Spec {
                fault: Some(fault),
                ..base.clone()
            };
            for threads in [1, 8] {
                let f = on(&spec, threads);
                assert!(!f.is_empty(), "seed {seed}, {fault:?}: nothing found");
                let mut c = codes(&f);
                c.dedup();
                assert_eq!(
                    c,
                    &[code][..],
                    "seed {seed}, {fault:?}, {threads} threads: {f:#?}"
                );
                for x in f.iter().filter(|x| x.code == code) {
                    match fault {
                        Fault::Starved => assert_eq!(x.details["wanted"], 4, "{x:?}"),
                        Fault::Neck => {
                            assert_eq!(x.details["rule_nm"], 500_000, "{x:?}");
                            assert!(x.details["width_nm"].as_i64().unwrap() < 500_000, "{x:?}");
                        }
                        _ => assert_eq!(x.details["reference"], "in2", "{x:?}"),
                    }
                }
            }
        }
    }
}

/// ryueda 16.D's copper and SMT faults (plan 1546 Task 20): each, drawn on
/// a seeded board that is clean without it, gives exactly its code, on
/// one thread and eight.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards")]
fn copper_and_smt_faults_give_exactly_their_findings() {
    let on = |spec: &Spec, threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| check(spec))
    };
    for seed in 0..8u64 {
        let base = board_gen::seeded(seed);
        let n = (0..base.count())
            .find(|&n| base.straight(n))
            .expect("a straight connection");
        let four = Spec {
            layers: 4,
            ..base.clone()
        };
        let seeded = board_gen::seeded(seed);
        let planes = Spec {
            layers: 4,
            planes: true,
            cols: 6,
            via_every: 4,
            parts: seeded.parts.max(12),
            ..seeded
        };
        for clean in [&base, &four, &planes] {
            let f = check(clean);
            assert!(f.is_empty(), "seed {seed}: {f:#?}");
        }
        let cases = [
            (&base, Fault::Antenna(n), Code::CopperAntenna),
            (&base, Fault::AcuteJoin(n), Code::CopperAcuteAngle),
            (&base, Fault::Sliver, Code::CopperSliver),
            (&four, Fault::LayerPair, Code::DrcLayerPair),
            (&base, Fault::CornerBend(n), Code::SmdToCorner),
            (&base, Fault::NeckDown(n), Code::SmdNeck),
            (&base, Fault::CornerEntry(n), Code::SmdEntry),
            // Connection 0 goes by through vias, its net `in2`'s plane.
            (&planes, Fault::FarCap(0), Code::SmdToPlane),
        ];
        for (spec, fault, code) in cases {
            let spec = Spec {
                fault: Some(fault),
                ..spec.clone()
            };
            for threads in [1, 8] {
                let f = on(&spec, threads);
                let mut c = codes(&f);
                c.dedup();
                assert_eq!(
                    c,
                    &[code][..],
                    "seed {seed}, {fault:?}, {threads} threads: {f:#?}"
                );
            }
        }
    }
}

/// ryueda 16.E's placement, assembly and jumper faults (plan 1584 Task
/// 25): each, drawn on a seeded board that is clean without it, gives
/// exactly its code, on one thread and eight.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards")]
fn placement_faults_give_exactly_their_findings() {
    let on = |spec: &Spec, threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| check(spec))
    };
    for seed in 0..8u64 {
        let base = board_gen::seeded(seed);
        let f = check(&base);
        assert!(f.is_empty(), "seed {seed}: {f:#?}");
        let n = base.count() / 2;
        let cases = [
            (Fault::SpacingTooClose, Code::DrcComponentSpacing),
            (Fault::TurnedWrong(n), Code::PlacementOrientation),
            (Fault::WrongSide(n), Code::PlacementSide),
            (Fault::OutOfRoom(n), Code::RoomOutside),
            (Fault::IntoStrictRoom(n), Code::RoomIntruder),
            (Fault::UnderPart, Code::DrcUnderPart),
            (Fault::OpenJumperBridged, Code::JumperStateMismatch),
            (Fault::LegsKeepout(n), Code::DrcKeepoutHeight),
        ];
        for (fault, code) in cases {
            let spec = Spec {
                fault: Some(fault),
                ..base.clone()
            };
            for threads in [1, 8] {
                let f = on(&spec, threads);
                let mut c = codes(&f);
                c.dedup();
                assert_eq!(
                    c,
                    &[code][..],
                    "seed {seed}, {fault:?}, {threads} threads: {f:#?}"
                );
            }
        }
    }
}

/// ryueda 16.F's routing and electrical faults (plan 1664 Task 24): each,
/// drawn on a seeded board that is clean without it, gives exactly its
/// code, on one thread and eight. `stub_max` has no fault here: a stub
/// hangs a third pad off a chain, and the generated nets join two.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards")]
fn routing_faults_give_exactly_their_findings() {
    let on = |spec: &Spec, threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| check(spec))
    };
    for seed in 0..8u64 {
        let base = board_gen::seeded(seed);
        let four = Spec {
            layers: 4,
            ..base.clone()
        };
        let one = Spec {
            channels: 1,
            ..base.clone()
        };
        for clean in [&base, &four, &one] {
            let f = check(clean);
            assert!(f.is_empty(), "seed {seed}: {f:#?}");
        }
        let straight = (0..base.count())
            .find(|&n| base.straight(n) && spec_same_row(&base, n + 1))
            .expect("a straight connection before another in its row");
        let vias = (0..base.count() - 1)
            .find(|&n| base.by_vias(n))
            .expect("a connection by vias");
        let inner = (0..four.count() - 1)
            .find(|&n| four.inner(n))
            .expect("a connection on in1");
        let within = (0..base.count() - 1)
            .find(|&n| base.straight(n) && n % base.parts + 1 < base.parts)
            .expect("a straight connection within a channel");
        let cases = [
            (&base, Fault::OffLayer(vias), Code::RouteLayer),
            (&base, Fault::OddVia(vias), Code::DrcViaStyle),
            (&base, Fault::ManyVias(vias), Code::RouteViaCount),
            (&base, Fault::RightAngle(straight), Code::RouteCorner),
            (&base, Fault::Parallel(straight), Code::RouteParallel),
            (&four, Fault::ViaStub(inner), Code::ViaStub),
            (&base, Fault::Delay(within), Code::DrcDelay),
            (&base, Fault::Creepage(straight), Code::DrcCreepage),
            (&four, Fault::LayerClearance(inner), Code::DrcLayerClearance),
            (&one, Fault::Unconnected, Code::PinUnconnected),
        ];
        for (spec, fault, code) in cases {
            let spec = Spec {
                fault: Some(fault),
                ..spec.clone()
            };
            for threads in [1, 8] {
                let f = on(&spec, threads);
                let mut c = codes(&f);
                c.dedup();
                assert_eq!(
                    c,
                    &[code][..],
                    "seed {seed}, {fault:?}, {threads} threads: {f:#?}"
                );
            }
        }
    }
}

/// ryueda 16.G's test point faults (plan 1701 Task 11): each, drawn on a
/// seeded board that is clean without it, gives exactly its code, on one
/// thread and eight.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards")]
fn testpoint_faults_give_exactly_their_findings() {
    let on = |spec: &Spec, threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| check(spec))
    };
    for seed in 0..8u64 {
        let base = board_gen::seeded(seed);
        let f = check(&base);
        assert!(f.is_empty(), "seed {seed}: {f:#?}");
        // A connection within a channel, so parts n and n + 1 share its net.
        let n = (1..base.count() - 1)
            .find(|&n| n % base.parts + 1 < base.parts)
            .expect("a connection within a channel");
        let cases = [
            (Fault::TpSmall(n), Code::TestpointStyle, Some("size")),
            (Fault::TpClose(n), Code::TestpointStyle, Some("spacing")),
            (Fault::TpNearPart(n), Code::TestpointStyle, Some("to_part")),
            (Fault::TpMissing(n), Code::TestpointMissing, None),
            (Fault::TpExtra(n), Code::TestpointExtra, None),
        ];
        for (fault, code, fact) in cases {
            let spec = Spec {
                fault: Some(fault),
                ..base.clone()
            };
            for threads in [1, 8] {
                let f = on(&spec, threads);
                let mut c = codes(&f);
                c.dedup();
                assert_eq!(
                    c,
                    &[code][..],
                    "seed {seed}, {fault:?}, {threads} threads: {f:#?}"
                );
                if let Some(fact) = fact {
                    assert!(
                        f.iter().all(|x| x.details["fact"] == fact),
                        "seed {seed}, {fault:?}: {f:#?}"
                    );
                }
            }
        }
    }
}

/// ryueda 16.F: `Spec::bar()`'s 64 scoped rules, carrying 16.F's keys
/// (plan 1664 Task 24), are inert: the bar's board says what it says
/// without them, so the bar times lookups, not findings.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: the bar's board")]
fn the_bars_scoped_rules_are_inert() {
    let codes_of = |scoped_many: bool| {
        let f = check(&Spec {
            scoped_many,
            ..Spec::bar()
        });
        let mut c: Vec<String> = f
            .iter()
            .map(|x| format!("{:?} {:?}", x.code, x.refs))
            .collect();
        c.sort();
        c
    };
    assert_eq!(codes_of(true), codes_of(false));
}

/// ryueda 16.B: mask, paste and designator faults on seeded boards each
/// give exactly their code, on one thread and eight.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards checked")]
fn opening_and_designator_faults_give_exactly_their_findings() {
    for seed in 0..16u64 {
        let base = board_gen::seeded(seed);
        let Some(n) = (0..base.count()).find(|&n| !base.bottom(n)) else {
            continue;
        };
        let cases: Vec<(Spec, Code)> = vec![
            (
                Spec {
                    fault: Some(Fault::RefOnPad(n)),
                    ..base.clone()
                },
                Code::SilkOverPad,
            ),
            (
                Spec {
                    fault: Some(Fault::RefTurned(n)),
                    ..base.clone()
                },
                Code::DesignatorUnreadable,
            ),
            (
                Spec {
                    rules: Some(
                        serde_json::json!({"defaults": {"mask": {"expansion_nm": -10000}}}),
                    ),
                    ..base.clone()
                },
                Code::DrcMaskOnPad,
            ),
            (
                Spec {
                    rules: Some(serde_json::json!({"defaults": {"paste": {"margin_nm": 50000}}})),
                    ..base.clone()
                },
                Code::DrcPasteOffPad,
            ),
        ];
        for (spec, code) in cases {
            for threads in [1, 8] {
                let f = rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .build()
                    .unwrap()
                    .install(|| check(&spec));
                // A designator on pad 1 spans pad 2 too: one code, perhaps twice.
                let mut c = codes(&f);
                c.dedup();
                assert_eq!(c, [code], "seed {seed}, {threads} threads: {f:?}");
            }
        }
    }
}

/// ryueda 16.B's departure: designators shown [`board_gen::ABOVE`] their
/// parts, 1.175 mm, lie under no part and on no pad on any seeded board;
/// at 1.5 mm the text touched the row above's courtyard
/// (designator_under_part). Side by side they may overlap (`silk_overlap`,
/// a warning): the rows' pitch, not their height, sets that.
#[test]
fn designators_above_their_parts_lie_under_no_part_and_on_no_pad() {
    for seed in 0..16u64 {
        let spec = Spec {
            designators: true,
            ..board_gen::seeded(seed)
        };
        let f = check(&spec);
        let bad: Vec<&drc::Finding> = f
            .iter()
            .filter(|x| {
                matches!(
                    x.code,
                    Code::DesignatorUnderPart | Code::SilkOverPad | Code::SilkTextSmall
                )
            })
            .collect();
        assert!(bad.is_empty(), "seed {seed}: {bad:?}");
    }
}

fn spec_same_row(s: &Spec, n: usize) -> bool {
    n / s.cols == (n + 1) / s.cols
}

#[test]
fn a_seeded_board_checks_alike_on_one_thread_and_eight() {
    let spec = Spec {
        fault: Some(Fault::Short(1)),
        ..board_gen::seeded(7)
    };
    let run = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| serde_json::to_string(&check(&spec)).unwrap())
    };
    assert_eq!(run(1), run(8));
}

/// Seeded boards on 2, 4 and 6 copper layers, inner connections and parts
/// on the bottom among them, have no findings at all, alike on one thread
/// and eight (ryueda 7.A).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: 32 boards checked")]
fn generated_multilayer_boards_are_clean() {
    let mut layered = 0;
    let mut bottoms = 0;
    for seed in 0..32u64 {
        let spec = board_gen::seeded_multilayer(seed);
        layered += usize::from(spec.layers > 2);
        bottoms += usize::from((0..spec.count()).any(|n| spec.bottom(n)));
        let run = |threads| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| check(&spec))
        };
        let one = run(1);
        assert!(
            one.is_empty(),
            "seed {seed} ({} layers, bottom every {}): {:?}",
            spec.layers,
            spec.bottom_every,
            &one[..one.len().min(5)]
        );
        if seed % 4 == 0 {
            assert_eq!(
                serde_json::to_string(&one).unwrap(),
                serde_json::to_string(&run(8)).unwrap(),
                "seed {seed}"
            );
        }
    }
    assert!(
        layered >= 8 && bottoms >= 8,
        "{layered} layered, {bottoms} with bottom parts"
    );
}

/// Each seeded fault of 7.A's gives exactly its findings: a via cut short
/// of the bottom, a part turned over in place, another net's copper inside
/// a via's hole clearance.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards checked")]
fn each_seeded_layer_fault_gives_its_finding() {
    let mut tried = 0;
    let mut inner_moves = 0;
    for seed in 0..32u64 {
        let spec = board_gen::seeded_multilayer(seed);
        if spec.layers == 2 {
            continue;
        }
        tried += 1;
        let set = |f: &[drc::Finding]| -> std::collections::BTreeSet<String> {
            f.iter().map(|x| format!("{:?}", x.code)).collect()
        };
        // An inner connection's vias made blind, top to in1: their spans
        // alone. Its in1 leg moved to in2, below them: it meets neither via,
        // so exactly its net opens as well.
        if let Some(n) = (0..spec.count() - 1).find(|&n| spec.inner(n)) {
            let blind = check(&Spec {
                fault: Some(Fault::InnerBlind(n)),
                ..spec.clone()
            });
            assert_eq!(
                codes(&blind),
                [Code::DrcViaSpan, Code::DrcViaSpan],
                "seed {seed}: {blind:?}"
            );
            let moved = check(&Spec {
                fault: Some(Fault::InnerMove(n)),
                ..spec.clone()
            });
            let opens: Vec<&drc::Finding> =
                moved.iter().filter(|f| f.code == Code::NetOpen).collect();
            assert_eq!(opens.len(), 1, "seed {seed}: {moved:?}");
            // The in2 leg meets neither blind via: copper reaching none of
            // its net's pads (#1388).
            let stranded = moved
                .iter()
                .filter(|f| f.code == Code::CopperDangling)
                .count();
            assert_eq!(stranded, 1, "seed {seed}: {moved:?}");
            // And four antennae (ryueda 16.D): the stranded leg's two ends,
            // and both blind vias, now joined on the top alone.
            let antennae = moved
                .iter()
                .filter(|f| f.code == Code::CopperAntenna)
                .count();
            assert_eq!(antennae, 4, "seed {seed}: {moved:?}");
            assert_eq!(
                moved.len(),
                8,
                "seed {seed}: the two spans, the open, the stranded leg and its antennae: {moved:?}"
            );
            inner_moves += 1;
        }
        if let Some(v) = (0..spec.count() - 1).find(|&n| spec.by_vias(n)) {
            let cut = check(&Spec {
                fault: Some(Fault::ViaToIn1(v)),
                ..spec.clone()
            });
            // The cut-off bottom leg's end and the via, joined on the top
            // alone, are antennae too (ryueda 16.D).
            assert_eq!(
                set(&cut),
                ["NetOpen", "DrcViaSpan", "CopperAntenna"]
                    .map(String::from)
                    .into_iter()
                    .collect(),
                "seed {seed}: {cut:?}"
            );
            assert_eq!(
                cut.iter().filter(|f| f.code == Code::DrcViaSpan).count(),
                1,
                "seed {seed}"
            );
            let gap = check(&Spec {
                fault: Some(Fault::HoleGap(v)),
                ..spec.clone()
            });
            // The stub is another net's track on its own, so it is also
            // copper reaching none of its net's pads (#1388).
            // Its two ends touch nothing: antennae (ryueda 16.D).
            let (ends, rest): (Vec<Code>, Vec<Code>) = codes(&gap)
                .into_iter()
                .partition(|c| *c == Code::CopperAntenna);
            assert_eq!(ends.len(), 2, "seed {seed}: {gap:?}");
            assert_eq!(
                rest,
                [Code::CopperDangling, Code::DrcHoleClearance],
                "seed {seed}: {gap:?}"
            );
            let hole = gap
                .iter()
                .find(|f| f.code == Code::DrcHoleClearance)
                .unwrap();
            assert_eq!(hole.details["rule_nm"], 200_000, "seed {seed}");
        }
        // A top part within a row turned over where it is: its nets open,
        // no courtyard overlap.
        if let Some(n) = (1..spec.count() - 1)
            .find(|&n| !spec.bottom(n) && !spec.bottom(n - 1) && !spec.bottom(n + 1))
        {
            let flipped = check(&Spec {
                fault: Some(Fault::Flip(n)),
                ..spec.clone()
            });
            assert!(!flipped.is_empty(), "seed {seed}");
            // Its tracks, left on the top, now end on nothing: antennae
            // (ryueda 16.D).
            assert!(
                flipped
                    .iter()
                    .all(|f| matches!(f.code, Code::NetOpen | Code::CopperAntenna)),
                "seed {seed}: {flipped:?}"
            );
        }
    }
    assert!(tried >= 8, "{tried}");
    assert!(inner_moves >= 4, "{inner_moves}");
}

/// Every file a seeded board writes reads back and writes the same bytes,
/// at the format it needs: files holding nothing new say format 1.
#[test]
fn layers_on_disk_round_trip() {
    for seed in [0u64, 1, 2, 3, 5, 8] {
        let spec = board_gen::seeded_multilayer(seed);
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let mut seen = 0;
        let mut stack = vec![d.path().join("boards")];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = e.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let v: serde_json::Value = serde_json::from_str(&text).unwrap();
                let kind = v["kind"].as_str().unwrap().to_owned();
                let mut bare = v.clone();
                bare.as_object_mut().unwrap().remove("kind");
                bare.as_object_mut().unwrap().remove("format");
                assert_eq!(
                    v["format"],
                    ryueda::conn::format_of(&kind, &bare),
                    "{}",
                    path.display()
                );
                assert_eq!(ryueda::canonical::to_string(&v), text, "{}", path.display());
                seen += 1;
            }
        }
        assert!(seen > 0);
        let p = ryueda::project::Project::load(d.path()).unwrap();
        assert!(
            p.faults().iter().all(|f| !f.is_error()),
            "seed {seed}: {:?}",
            p.faults()
        );
    }
}

fn check_all(spec: &Spec) -> drc::BoardCheck {
    let d = tempfile::tempdir().unwrap();
    board_gen::write(d.path(), spec);
    let p = ryueda::project::Project::load(d.path()).unwrap();
    assert!(p.faults().iter().all(|f| !f.is_error()), "{:?}", p.faults());
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let c = drc::check(&p, &p.boards[&id]).unwrap();
    raised(&c.findings);
    c
}

fn tracks_of(spec: &Spec) -> usize {
    let d = tempfile::tempdir().unwrap();
    board_gen::write(d.path(), spec);
    std::fs::read_dir(d.path().join("boards/main/tracks"))
        .unwrap()
        .count()
}

/// Board rules raise exactly the findings they should (ryueda 7.B): a
/// clearance just over the gap between neighbouring rows gives gaps and
/// nothing else, the preset's own gives none, a width a nanometre over
/// the tracks' gives one finding a track; waiving every gap clears the
/// board, and a track nudged a nanometre closer exceeds its waivers.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards checked")]
fn rules_raise_exactly_the_findings_they_should() {
    let floor = ryueda::board::preset::JLC_2L.clearance_nm;
    for seed in 0..16u64 {
        let spec = board_gen::seeded(seed);
        // Neighbouring rows' tracks run along the rows' centres, the row
        // pitch apart: their copper is the pitch less a track's width
        // apart. A nanometre over that, every row's track is under it
        // (pads, wider than tracks, closer still).
        let gap = spec.pitch.1 - spec.width;
        let ruled = |rules: serde_json::Value| Spec {
            rules: Some(rules),
            ..spec.clone()
        };
        let over = ruled(serde_json::json!({"defaults": {"clearance_nm": gap + 1}}));
        let c = check_all(&over);
        assert!(!c.findings.is_empty(), "seed {seed}");
        assert!(
            c.findings.iter().all(|f| f.code == Code::DrcClearance),
            "seed {seed}: {:?}",
            &c.findings[..c.findings.len().min(5)]
        );
        let at_floor = check_all(&ruled(
            serde_json::json!({"defaults": {"clearance_nm": floor}}),
        ));
        assert!(
            at_floor.findings.is_empty(),
            "seed {seed}: {:?}",
            at_floor.findings
        );
        let wide = check_all(&ruled(
            serde_json::json!({"defaults": {"track_width_nm": spec.width + 1}}),
        ));
        assert!(
            wide.findings.iter().all(|f| f.code == Code::DrcTrackWidth),
            "seed {seed}: {:?}",
            &wide.findings[..wide.findings.len().min(5)]
        );
        assert_eq!(wide.findings.len(), tracks_of(&spec), "seed {seed}");

        // Every gap waived at its own distance: no errors, none unused.
        // Past the cap (#1358) a code lists its first thousand, unwaived
        // ones first, so the waivers are written in rounds, as an agent
        // would: each round waives what the check lists, and the next
        // lists the gaps still unwaived.
        let total = c.findings.len() + c.truncated.values().map(|t| t.count).sum::<usize>();
        let mut waivers = serde_json::Map::new();
        let mut rules = serde_json::json!({"defaults": {"clearance_nm": gap + 1}});
        let mut last: Option<drc::BoardCheck> = None;
        for round in 0.. {
            assert!(round < 10, "seed {seed}: waivers don't converge");
            let before = waivers.len();
            let listed = last.as_ref().unwrap_or(&c);
            for f in listed.findings.iter().filter(|f| f.waived.is_none()) {
                waivers.insert(
                    f.id.clone(),
                    serde_json::json!({"code": f.code, "refs": f.refs, "reason": "seeded",
                        "by": "agent", "limit": f.details["distance_nm"]}),
                );
            }
            rules = serde_json::json!({"defaults": {"clearance_nm": gap + 1}, "waivers": waivers});
            assert!(
                waivers.len() > before,
                "seed {seed}: round {round} waived nothing"
            );
            let now = check_all(&ruled(rules.clone()));
            let done = now.errors() == 0;
            last = Some(now);
            if done {
                break;
            }
        }
        let waived = last.unwrap();
        assert_eq!(waived.waived(), total, "seed {seed}");
        assert!(
            waived.findings.iter().all(|f| f.code != Code::WaiverUnused),
            "seed {seed}"
        );

        // A connection within a row below the first, on top, moved a
        // nanometre towards the row above: the gaps it shares with that
        // row get worse than their waivers, and only those.
        let n = (spec.cols..spec.count() - 1)
            .find(|&n| spec_same_row(&spec, n) && !spec.by_vias(n))
            .unwrap();
        let nudged = check_all(&Spec {
            fault: Some(Fault::Nudge(n)),
            rules: Some(rules),
            ..spec.clone()
        });
        let exceeded: Vec<&drc::Finding> = nudged
            .findings
            .iter()
            .filter(|f| f.details.get("waiver_exceeded").is_some())
            .collect();
        assert!(!exceeded.is_empty(), "seed {seed}");
        let track = format!("main:track/t{n}_");
        assert!(
            exceeded
                .iter()
                .all(|f| f.refs.iter().any(|r| r.starts_with(&track))),
            "seed {seed}: {exceeded:?}"
        );
        assert_eq!(nudged.errors(), exceeded.len(), "seed {seed}");
        assert!(exceeded.iter().all(|f| f.is_error()), "seed {seed}");
    }
}

/// A seeded `rules.json` (defaults, two classes, waivers) reads back and
/// writes the same bytes (ryueda 7.B).
#[test]
fn rules_on_disk_round_trip() {
    for seed in [0u64, 3, 9] {
        let mut s = seed;
        let mut draw = |lo: i64, span: i64| lo + (board_gen::next(&mut s) as i64).rem_euclid(span);
        let rules = serde_json::json!({
            "defaults": {"clearance_nm": draw(100_000, 200_000), "track_width_nm": draw(100_000, 300_000),
                "via": {"drill_nm": 300_000, "diameter_nm": draw(600_000, 200_000)}},
            "classes": {
                "power": {"track_width_nm": draw(300_000, 500_000), "clearance_nm": draw(150_000, 100_000)},
                "signal": {"clearance_nm": draw(100_000, 100_000),
                    "pour": {"clearance_nm": draw(200_000, 100_000)}}},
            "waivers": {
                format!("{:016x}", draw(0, i64::MAX)): {"code": "drc_clearance",
                    "refs": ["main:R1/1", "main:R2/1"], "reason": "measured", "by": "agent",
                    "limit": draw(50_000, 50_000)},
                format!("{:016x}", draw(0, i64::MAX)): {"code": "drc_track_width",
                    "refs": ["main:track/t0_0"], "reason": "neck", "by": "agent"}},
        });
        let d = tempfile::tempdir().unwrap();
        board_gen::write(
            d.path(),
            &Spec {
                rules: Some(rules),
                ..board_gen::seeded(seed)
            },
        );
        let path = d.path().join("boards/main/rules.json");
        let text = std::fs::read_to_string(&path).unwrap();
        let p = ryueda::project::Project::load(d.path()).unwrap();
        let id = ryueda::id::Id::parse("main", "board").unwrap();
        let loaded = p.boards[&id].rules.as_ref().unwrap();
        let file = loaded.item.as_ref().unwrap();
        let mut v = serde_json::to_value(file).unwrap();
        v["format"] = serde_json::json!(ryueda::conn::format_of("ryueda.board-rules", &v));
        v["kind"] = serde_json::json!("ryueda.board-rules");
        assert_eq!(ryueda::canonical::to_string(&v), text, "seed {seed}");
    }
}

/// A generated part's pad reference, as the board names it.
fn pad_ref(c: &drc::BoardCheck, occurrence: &str, number: &str) -> String {
    c.shapes
        .pads
        .iter()
        .find(|p| p.occurrence == occurrence && p.number.as_deref() == Some(number))
        .unwrap_or_else(|| panic!("{occurrence}/{number}"))
        .reference
        .clone()
}

/// Constraints and keepouts give exactly their findings (ryueda 7.C):
/// each part near its neighbour's pad at the gap between them holds, a
/// nanometre under fails once a pair; the leftmost parts hold to the left
/// edge at its distance and fail a nanometre under; a keepout over a
/// track or a part gives findings of that alone; drawings give none.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards checked")]
fn constraints_and_keepouts_give_exactly_their_findings() {
    use board_gen::{MARGIN, MM, PAD, UM};
    use serde_json::json;
    for seed in 0..16u64 {
        let spec = board_gen::seeded(seed);
        let base = check_all(&spec);
        assert!(base.findings.is_empty(), "seed {seed}");
        let same_row = |n: usize| n / spec.cols == (n + 1) / spec.cols;
        // Within a row, part n's pad 2 and part n + 1's pad 1 face each
        // other: their centres a pitch less twice the pads' offset apart,
        // their copper a pad's width (0.56 mm) less.
        let gap = spec.pitch.0 - 2 * PAD - 560 * UM;
        let pairs: Vec<usize> = (0..spec.count() - 1).filter(|&n| same_row(n)).collect();
        let near = |d: i64| {
            Spec {
            constraints: pairs
                .iter()
                .map(|&n| {
                    (
                        n,
                        json!({"near": pad_ref(&base, &spec.occurrence(n + 1), "1"), "within_nm": d}),
                    )
                })
                .collect(),
            ..spec.clone()
        }
        };
        let at = check_all(&near(gap));
        assert!(
            at.findings.is_empty(),
            "seed {seed}: {:?}",
            &at.findings[..at.findings.len().min(3)]
        );
        let under = check_all(&near(gap - 1));
        assert!(
            under
                .findings
                .iter()
                .all(|f| f.code == Code::PlacementConstraintUnmet),
            "seed {seed}"
        );
        assert_eq!(under.findings.len(), pairs.len(), "seed {seed}");
        // The leftmost parts' courtyards (2 mm wide) lie MARGIN - 1 mm from
        // the left edge.
        let left: Vec<usize> = (0..spec.count()).filter(|&n| spec.leftmost(n)).collect();
        let edge = |d: i64| Spec {
            constraints: left
                .iter()
                .map(|&n| (n, json!({"edge": "left", "within_nm": d})))
                .collect(),
            ..spec.clone()
        };
        assert!(
            check_all(&edge(MARGIN - MM)).findings.is_empty(),
            "seed {seed}"
        );
        assert_eq!(
            check_all(&edge(MARGIN - MM - 1)).findings.len(),
            left.len(),
            "seed {seed}"
        );
        // A keepout keeping tracks over the middle of a connection's gap.
        let n = pairs[0];
        let base_tracks: Vec<&ryueda::board::shapes::TrackInfo> = base
            .shapes
            .tracks
            .iter()
            .filter(|t| t.id.as_str().starts_with(&format!("t{n}_")))
            .collect();
        let b = base_tracks[0].shape.bounds().unwrap();
        let (cx, cy) = ((b.min.x + b.max.x) / 2, (b.min.y + b.max.y) / 2);
        let square = |x: i64, y: i64, h: i64| {
            json!({"start": [x - h, y - h], "edges": [
                {"type": "line", "to": [x + h, y - h]}, {"type": "line", "to": [x + h, y + h]},
                {"type": "line", "to": [x - h, y + h]}, {"type": "line", "to": [x - h, y - h]}]})
        };
        let kept = check_all(&Spec {
            keepouts: vec![
                json!({"contour": square(cx, cy, 50 * UM), "layers": ["top"], "keeps": ["tracks"]}),
            ],
            ..spec.clone()
        });
        assert!(!kept.findings.is_empty(), "seed {seed}");
        assert!(
            kept.findings.iter().all(|f| f.code == Code::DrcKeepout
                && f.refs.iter().any(|r| r.contains(&format!(":track/t{n}_")))),
            "seed {seed}: {:?}",
            kept.findings
        );
        // A keepout keeping placements over one part's centre.
        let m = (spec.cols + 1).min(spec.count() - 1);
        let pm = base
            .shapes
            .pads
            .iter()
            .filter(|p| p.occurrence == spec.occurrence(m))
            .collect::<Vec<_>>();
        let (mx, my) = ((pm[0].at.x + pm[1].at.x) / 2, (pm[0].at.y + pm[1].at.y) / 2);
        let part = check_all(&Spec {
            keepouts: vec![
                json!({"contour": square(mx, my, 100 * UM), "layers": ["all"], "keeps": ["placements"]}),
            ],
            ..spec.clone()
        });
        assert_eq!(part.findings.len(), 1, "seed {seed}: {:?}", part.findings);
        assert_eq!(part.findings[0].code, Code::DrcKeepout);
        // Drawings add nothing: inside the outline, since silk crossing it
        // is `silk_off_board` (ryueda 2.C, #1280).
        let drawn = check_all(&Spec {
            drawings: vec![
                json!({"layer": "silk.top", "type": "line", "start": [MM / 2, MM / 2], "end": [MM, MM], "width_nm": 150_000}),
                json!({"layer": "comments", "type": "text", "text": "seed", "at": [MM, MM], "size_nm": [MM, MM], "thickness_nm": 150_000}),
            ],
            ..spec.clone()
        });
        assert!(
            drawn.findings.is_empty(),
            "seed {seed}: {:?}",
            drawn.findings
        );
    }
}

/// The legaliser keeps the part's own designator clear (ryueda 26.B,
/// #1813): over the seeded boards, each of the first parts legalised near
/// its right-hand neighbour's first pad within 2 mm, where designators
/// crowd, written where the answer says (its designator too, when it
/// moved), adds no designator finding of its own.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards checked")]
fn legalised_places_keep_their_designators_clear() {
    use board_gen::MM;
    use ryueda::board::file::{Constraint, PlacementSide};
    let (mut placed, mut no_room, mut moved) = (0, 0, 0);
    for seed in 0..8u64 {
        let spec = board_gen::seeded(seed);
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        // The resistor's designator is the footprint's own, above it, as
        // a KiCad footprint's is: placements override nothing, so the
        // legaliser may move it (the generated boards draw designators
        // only from placements' --ref-at, which it never moves).
        let fp = d.path().join("library/footprints/r_0402.json");
        let mut f: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&fp).unwrap()).unwrap();
        f["fields"]["reference"] = serde_json::json!({
            "layer": "silk.top", "at": [0, board_gen::ABOVE],
            "size_nm": [1_000_000, 1_000_000], "thickness_nm": 150_000
        });
        std::fs::write(&fp, serde_json::to_vec(&f).unwrap()).unwrap();
        let p = ryueda::project::Project::load(d.path()).unwrap();
        let id = ryueda::id::Id::parse("main", "board").unwrap();
        let c = drc::check(&p, &p.boards[&id]).unwrap();
        let design = ryueda::id::Id::parse("d", "design").unwrap();
        let (_, occs) = ryueda::board::occ::occurrences(&p, &design).unwrap();
        let mine = |found: &[drc::Finding], owner: &str| {
            found
                .iter()
                .filter(|f| {
                    f.details.get("designator") == Some(&serde_json::Value::Bool(true))
                        && f.refs.iter().any(|r| r == owner)
                })
                .count()
        };
        for m in 0..4.min(spec.cols.saturating_sub(1)) {
            let occurrence = spec.occurrence(m);
            let o = occs.iter().find(|o| o.reference == occurrence).unwrap();
            let owner = format!("main:{}", o.label());
            let cs = [Constraint::Near {
                near: pad_ref(&c, &spec.occurrence(m + 1), "1"),
                within_nm: 2 * MM,
            }];
            let found = match ryueda::board::place::legalise(
                "main",
                &c.shapes,
                &c.rules,
                &c.preset,
                &ryueda::board::place::Ask {
                    occ: o,
                    rotation_mdeg: 0,
                    side: PlacementSide::Top,
                    constraints: &cs,
                    now: None,
                    fields: &Default::default(),
                    strict: true,
                },
            ) {
                Ok(v) => v,
                Err(e) if e.code == Code::PlacementNoRoom => {
                    no_room += 1;
                    continue;
                }
                Err(e) => panic!("seed {seed} {occurrence}: {e:?}"),
            };
            let path = d.path().join(format!(
                "boards/main/placements/{}.json",
                occurrence.replace('/', ".")
            ));
            let was = std::fs::read(&path).unwrap();
            let mut pl: serde_json::Value = serde_json::from_slice(&was).unwrap();
            pl["at"] = found["at"].clone();
            pl["rotation_mdeg"] = 0.into();
            if let Some(dsg) = found.get("designator") {
                moved += 1;
                pl["fields"]["reference"]["at"] = dsg["ref_at"].clone();
                pl["fields"]["reference"]["rotation_mdeg"] = dsg["rotation_mdeg"].clone();
            }
            std::fs::write(&path, serde_json::to_vec(&pl).unwrap()).unwrap();
            let q = ryueda::project::Project::load(d.path()).unwrap();
            let after = drc::check(&q, &q.boards[&id]).unwrap();
            assert_eq!(
                mine(&after.findings, &owner),
                0,
                "seed {seed} {occurrence} at {found}: {:?}",
                after
                    .findings
                    .iter()
                    .filter(|f| f.refs.contains(&owner))
                    .collect::<Vec<_>>()
            );
            std::fs::write(&path, was).unwrap();
            placed += 1;
        }
    }
    println!("{placed} placed ({moved} designators moved), {no_room} without room");
    assert!(placed > no_room, "{placed} placed, {no_room} without room");
    assert!(
        moved > 0,
        "no designator had to move: the property is vacuous"
    );
}

/// The legaliser on generated boards (ryueda 7.C): a part asked to sit
/// near its neighbour's pad finds a place where, moved there, it adds only
/// opens; asked to touch a pad inside another courtyard, it says no room.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards checked")]
fn the_legaliser_finds_room_or_says_why() {
    use board_gen::{MM, PAD, UM};
    use ryueda::board::file::{Constraint, PlacementSide};
    for seed in 0..8u64 {
        let spec = board_gen::seeded(seed);
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let p = ryueda::project::Project::load(d.path()).unwrap();
        let id = ryueda::id::Id::parse("main", "board").unwrap();
        let c = drc::check(&p, &p.boards[&id]).unwrap();
        let design = ryueda::id::Id::parse("d", "design").unwrap();
        let (_, occs) = ryueda::board::occ::occurrences(&p, &design).unwrap();
        let m = spec.cols / 2;
        let o = occs
            .iter()
            .find(|o| o.reference == spec.occurrence(m))
            .unwrap();
        let target = pad_ref(&c, &spec.occurrence(m + 1), "1");
        let gap = spec.pitch.0 - 2 * PAD - 560 * UM;
        let ask = |within_nm: i64| {
            let cs = [Constraint::Near {
                near: target.clone(),
                within_nm,
            }];
            ryueda::board::place::legalise(
                "main",
                &c.shapes,
                &c.rules,
                &c.preset,
                &ryueda::board::place::Ask {
                    occ: o,
                    rotation_mdeg: 0,
                    side: PlacementSide::Top,
                    constraints: &cs,
                    now: None,
                    fields: &Default::default(),
                    strict: true,
                },
            )
        };
        let found = ask(gap + MM).unwrap();
        // Moved there: nothing but opens.
        let path = d.path().join(format!(
            "boards/main/placements/{}.json",
            spec.occurrence(m).replace('/', ".")
        ));
        let text = format!(
            r#"{{"at":[{},{}],"format":1,"kind":"ryueda.placement","rotation_mdeg":0}}"#,
            found["at"][0], found["at"][1]
        );
        std::fs::write(&path, text).unwrap();
        let p = ryueda::project::Project::load(d.path()).unwrap();
        let moved = drc::check(&p, &p.boards[&id]).unwrap();
        // Its tracks now end where its pads were: antennae (ryueda 16.D).
        assert!(
            moved
                .findings
                .iter()
                .all(|f| matches!(f.code, Code::NetOpen | Code::CopperAntenna)),
            "seed {seed}: {:?}",
            moved.findings
        );
        assert_eq!(
            ask(1).unwrap_err().code,
            Code::PlacementNoRoom,
            "seed {seed}"
        );
    }
}

/// Placements with constraints, keepouts and drawings written by a seeded
/// board read back at the format they need and write the same bytes
/// (ryueda 7.C).
#[test]
fn placements_keepouts_and_drawings_round_trip() {
    use board_gen::{MM, UM};
    use serde_json::json;
    for seed in [0u64, 4, 9] {
        let spec = Spec {
            constraints: vec![
                (0, json!({"near": "main:R2/1", "within_nm": 2 * MM})),
                (0, json!({"side": "top"})),
                (1, json!({"edge": "any", "within_nm": 5 * MM})),
            ],
            keepouts: vec![json!({"contour": {"start": [0, 0], "edges": [
                {"type": "line", "to": [MM, 0]}, {"type": "arc", "mid": [MM + 500 * UM, 500 * UM], "to": [MM, MM]},
                {"type": "line", "to": [0, MM]}, {"type": "line", "to": [0, 0]}]},
                "layers": ["top", "bottom"], "keeps": ["holes", "vias"]})],
            drawings: vec![
                json!({"layer": "fab.bottom", "type": "circle", "center": [MM, MM], "radius_nm": 300 * UM, "width_nm": 100 * UM}),
            ],
            ..board_gen::seeded(seed)
        };
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let mut seen = 0;
        for sub in ["placements", "keepouts", "drawings"] {
            for e in std::fs::read_dir(d.path().join("boards/main").join(sub))
                .unwrap()
                .flatten()
            {
                let text = std::fs::read_to_string(e.path()).unwrap();
                let v: serde_json::Value = serde_json::from_str(&text).unwrap();
                let kind = v["kind"].as_str().unwrap().to_owned();
                let mut bare = v.clone();
                bare.as_object_mut().unwrap().remove("kind");
                bare.as_object_mut().unwrap().remove("format");
                assert_eq!(
                    v["format"],
                    ryueda::conn::format_of(&kind, &bare),
                    "{}",
                    e.path().display()
                );
                assert_eq!(ryueda::canonical::to_string(&v), text);
                seen += 1;
            }
        }
        assert!(seen >= 3);
        let p = ryueda::project::Project::load(d.path()).unwrap();
        let id = ryueda::id::Id::parse("main", "board").unwrap();
        let b = &p.boards[&id];
        assert!(
            b.faults().iter().all(|f| !f.is_error()),
            "seed {seed}: {:?}",
            b.faults()
        );
        assert_eq!(b.keepouts.len(), 1);
        assert_eq!(b.drawings.len(), 1);
        let first = b
            .placements
            .values()
            .find_map(|l| l.item.as_ref().ok().filter(|pl| !pl.constraints.is_empty()));
        assert!(first.is_some());
    }
}

/// A seeded board's project, loaded.
fn load(spec: &Spec) -> (tempfile::TempDir, ryueda::project::Project) {
    let d = tempfile::tempdir().unwrap();
    board_gen::write(d.path(), spec);
    let p = ryueda::project::Project::load(d.path()).unwrap();
    assert!(p.faults().iter().all(|f| !f.is_error()), "{:?}", p.faults());
    (d, p)
}

/// Planes on seeded boards of four layers or more (ryueda 7.D): a whole
/// `in1` plane of the first chain's net, a whole `bottom` pour of the
/// last's over it in priority, and a contour round one part on `top`.
/// They raise no finding but opens, starved thermals and empty fills,
/// none that names a pour; every fill is exactly clear of other nets'
/// copper by its clearance; one thread and eight alike.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards filled")]
fn planes_are_clean_and_fills_find_nothing() {
    use board_gen::MM;
    use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
    use serde_json::json;
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let mut done = 0;
    for seed in 0..200u64 {
        if done == 16 {
            break;
        }
        let base = board_gen::seeded_multilayer(seed);
        if base.layers < 4 {
            continue;
        }
        done += 1;
        let (_d, p) = load(&base);
        let s = ryueda::board::shapes::build(&p, &p.boards[&id]).unwrap();
        let mut tracks: Vec<_> = s.tracks.iter().collect();
        tracks.sort_by(|a, b| a.id.cmp(&b.id));
        let first = tracks[0].net.clone();
        let last = tracks[tracks.len() - 1].net.clone();
        let m = (base.cols + 1).min(base.count() - 1);
        let pm: Vec<_> = s
            .pads
            .iter()
            .filter(|x| x.occurrence == base.occurrence(m))
            .collect();
        let (mx, my) = ((pm[0].at.x + pm[1].at.x) / 2, (pm[0].at.y + pm[1].at.y) / 2);
        let h = (pm[0].at.x - pm[1].at.x)
            .abs()
            .max((pm[0].at.y - pm[1].at.y).abs())
            / 2
            + MM;
        let round = json!({"start": [mx - h, my - h], "edges": [
            {"type": "line", "to": [mx + h, my - h]}, {"type": "line", "to": [mx + h, my + h]},
            {"type": "line", "to": [mx - h, my + h]}, {"type": "line", "to": [mx - h, my - h]}]});
        let spec = Spec {
            pours: vec![
                json!({"net": first, "layer": "in1", "whole": true}),
                json!({"net": last, "layer": "bottom", "whole": true, "priority": 1}),
                json!({"net": pm[0].net, "layer": "top", "contour": round}),
            ],
            ..base.clone()
        };
        let (_d, p) = load(&spec);
        let b = &p.boards[&id];
        let run = |threads| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| {
                    let s = ryueda::board::shapes::build(&p, b).unwrap();
                    let c = drc::check(&p, b).unwrap();
                    (s, c)
                })
        };
        let (s, c) = run(1);
        assert_eq!(s.pours.len(), 3, "seed {seed}");
        for f in &c.findings {
            assert!(
                matches!(
                    f.code,
                    Code::NetOpen | Code::PourThermalStarved | Code::PourEmpty
                ),
                "seed {seed}: {f:?}"
            );
            if f.code == Code::NetOpen {
                assert!(
                    !f.refs.iter().any(|r| r.contains(":pour/")),
                    "seed {seed}: {f:?}"
                );
            }
        }
        let opts = BodyOptions::default();
        let n = s.n();
        for f in &s.pours {
            let clearance = f.rules.clearance.value;
            let mut others: Vec<(&str, &ryu_board::shape::Shape)> = Vec::new();
            for x in s.pads.iter().filter(|x| x.on(f.layer, n)) {
                if x.net.as_deref() != Some(f.net.as_str()) {
                    others.push((&x.reference, &x.copper));
                }
            }
            for t in s
                .tracks
                .iter()
                .filter(|t| t.layer.index(n) == Some(f.layer))
            {
                if t.net != f.net {
                    others.push((t.id.as_str(), &t.shape));
                }
            }
            for v in s
                .vias
                .iter()
                .filter(|v| v.from <= f.layer && f.layer <= v.to)
            {
                if v.net != f.net {
                    others.push((v.id.as_str(), &v.shape));
                }
            }
            for g in s
                .pours
                .iter()
                .filter(|g| g.layer == f.layer && g.net != f.net)
            {
                for r in &g.regions {
                    others.push((g.id.as_str(), r));
                }
            }
            for r in &f.regions {
                let fill = Body::of_shape(r, &opts);
                for (what, shape) in &others {
                    assert_eq!(
                        measure::closer(&fill, &Body::of_shape(shape, &opts), clearance),
                        Verdict::No,
                        "seed {seed}: pour {} within {clearance} nm of {what}",
                        f.id
                    );
                }
            }
        }
        if done % 4 == 1 {
            let (s8, c8) = run(8);
            assert_eq!(s.pours, s8.pours, "seed {seed}");
            assert_eq!(
                serde_json::to_string(&c.findings).unwrap(),
                serde_json::to_string(&c8.findings).unwrap(),
                "seed {seed}"
            );
        }
    }
    assert_eq!(done, 16);
}

/// Seeded pours, whole and contoured, with cutouts and every option, read
/// back and write the same bytes at format 1.
#[test]
fn pours_round_trip() {
    use board_gen::{MM, UM};
    use serde_json::json;
    let square = |x: i64, y: i64, h: i64| {
        json!({"start": [x - h, y - h], "edges": [
            {"type": "line", "to": [x + h, y - h]}, {"type": "line", "to": [x + h, y + h]},
            {"type": "line", "to": [x - h, y + h]}, {"type": "line", "to": [x - h, y - h]}]})
    };
    for seed in [0u64, 4, 9] {
        let mut r = seed;
        let mut draw = |k: u64| board_gen::next(&mut r) % k;
        let net = "rail:gnd";
        let pours = vec![
            json!({"net": net, "layer": "top", "whole": true}),
            json!({"net": net, "layer": "bottom", "contour": square(5 * MM, 5 * MM, (2 + draw(3) as i64) * MM),
                   "cutouts": [square(5 * MM, 5 * MM, 500 * UM)],
                   "priority": 1 + draw(5) as i64, "clearance_nm": 200_000 + 10_000 * draw(10) as i64,
                   "min_width_nm": 150_000, "connect": "solid", "islands": "keep",
                   "thermal": {"gap_nm": 300_000 + draw(7) as i64 * UM, "spoke_nm": 400_000}}),
        ];
        let spec = Spec {
            pours,
            ..board_gen::seeded(seed)
        };
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let p = ryueda::project::Project::load(d.path()).unwrap();
        let id = ryueda::id::Id::parse("main", "board").unwrap();
        let b = &p.boards[&id];
        assert_eq!(b.pours.len(), 2);
        for (pid, l) in &b.pours {
            let pour = l.item.as_ref().unwrap();
            assert!(l.faults.iter().all(|f| !f.is_error()), "{:?}", l.faults);
            let path = d.path().join(format!("boards/main/pours/{pid}.json"));
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(
                ryueda::doc::to_string(pour, ryueda::board::file::POUR_KIND, 1),
                text,
                "{}",
                path.display()
            );
        }
    }
}

/// A write's lint sums, kept from the last write's (ryueda 16.K, #2367),
/// are fresh ones: priced by the net, the layer, the part, the side, the
/// room and the pour a finding's subject is in, with a rule of a person's,
/// over seeded edits of everything those ask of the board, and with the
/// prices, the preferences and the rules changed between them.
#[test]
fn kept_sums_equal_fresh_ones_after_every_edit() {
    use ryueda::board::{lint, live::Live};
    use serde_json::json;
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let (seeds, steps) = if cfg!(debug_assertions) {
        (4, 10)
    } else {
        (24, 24)
    };
    let mut found = std::collections::BTreeSet::new();
    for seed in 0..seeds {
        let spec = board_gen::Spec {
            designators: true,
            fault: Some(board_gen::Fault::LintRightAngle(0)),
            pours: vec![json!({"net": "rail:gnd", "layer": "bottom", "whole": true})],
            ..board_gen::seeded_multilayer(seed)
        };
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let mut files = board_gen::files(d.path());
        let mut r = seed;
        // Every rule a scope may price, by one thing after another.
        let prefs = |r: &mut u64| {
            let scopes = [
                json!({"layer": ["top"]}),
                json!({"side": "top"}),
                json!({"not": {"region": "e1"}}),
                json!({"in_pour": true}),
                json!({"part": "R1*"}),
                json!({"net": "*1*"}),
                json!({"kind": "via"}),
            ];
            let mut scoped = serde_json::Map::new();
            for (k, x) in lint::RULES.iter().enumerate() {
                for (s, scope) in scopes.iter().enumerate() {
                    let n = scoped.len();
                    let mut one = json!({"priority": n + 1, "rule": x.code(), "scope": scope,
                        "weight": 2 + board_gen::next(r) % 90});
                    if (k + s) % 5 == 0 {
                        one["severity"] = json!("off");
                    }
                    let p = json!({"scoped": {"s": one}});
                    let p: lint::Prefs = serde_json::from_value(p).unwrap();
                    if p.check("lint.json").is_empty() {
                        scoped.insert(format!("s{n}"), one);
                    }
                }
            }
            assert!(scoped.len() > 20, "{}", scoped.len());
            // And limits most of the board breaks.
            json!({"kind": lint::KIND, "format": lint::FORMAT, "scoped": scoped,
                "params": {"pcb_bends": {"bends_max": 0}, "pcb_detour": {"ratio_max": 1000},
                           "pcb_designator_far": {"far_max_nm": 100_000}}})
        };
        let put = |files: &mut std::collections::BTreeMap<String, Vec<u8>>,
                   path: &str,
                   v: &serde_json::Value| {
            files.insert(
                path.to_owned(),
                ryueda::canonical::to_string(v).into_bytes(),
            );
        };
        put(&mut files, "boards/main/lint.json", &prefs(&mut r));
        let rule = |max: u64| {
            json!({"kind": "ryueda.rule", "format": 2, "id": "u", "what": "Few corners",
                "select": {"kind": "net"}, "require": {"corners": {"max": max}}})
        };
        put(&mut files, "rules/u.json", &rule(0));
        let load = |f: &std::collections::BTreeMap<String, Vec<u8>>| {
            let none = Default::default();
            ryueda::project::Project::load_from(d.path(), f, &none, &ryueda::pin::NoPins).unwrap()
        };
        let p = load(&files);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        for step in 0..steps {
            match board_gen::next(&mut r) % 20 {
                16 | 17 => put(&mut files, "boards/main/lint.json", &prefs(&mut r)),
                18 => put(
                    &mut files,
                    "rules/u.json",
                    &rule(board_gen::next(&mut r) % 3),
                ),
                k => board_gen::edit(
                    &mut files,
                    &spec,
                    if k == 10 || k == 19 { 15 } else { k },
                    &mut r,
                ),
            }
            let p = load(&files);
            let b = &p.boards[&id];
            live.update(&p, b).unwrap();
            // Some writes are never summed: their edits add up.
            if board_gen::next(&mut r).is_multiple_of(4) {
                continue;
            }
            let prefs = lint::prefs(&p, b);
            let kept = lint::Sums::of(live.check(), &prefs);
            let fresh = lint::Sums::of(&ryueda::board::drc::check(&p, b).unwrap(), &prefs);
            assert_eq!(kept.score, fresh.score, "seed {seed} step {step}");
            assert_eq!(kept.findings(), fresh.findings(), "seed {seed} step {step}");
            assert!(kept.same(&fresh));
            found.extend(kept.findings().into_iter().map(|f| format!("{:?}", f.code)));
        }
    }
    assert!(found.len() > 5, "{found:?}");
}

/// Seeded sequences of edits (tracks added, moved and removed; parts
/// moved and turned; vias added and removed; a pour added and edited; a
/// component added to the design unplaced and removed; a net renamed;
/// undone by putting files back) carry one `Live` that, after every step, says what a check
/// built from the files says, fills included (design 924's invariant).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded edit sequences")]
fn live_equals_a_rebuild_after_every_edit() {
    use ryueda::board::live::{Live, Update, said};
    let mut how = std::collections::BTreeMap::new();
    // The same on the seeds whose vias leave unused copper out (ryueda 25.A).
    let mut flashing_how = std::collections::BTreeMap::new();
    let mut renames_named = 0;
    // How often each of 16.D's edit-judged codes stood after an edit: the
    // property proves their live scoping only where they come up.
    let mut seen_16d = std::collections::BTreeMap::new();
    // And 16.E's.
    let mut seen_16e = std::collections::BTreeMap::new();
    // And 16.F's, and how many via deletions were judged under vias_max.
    let mut seen_16f = std::collections::BTreeMap::new();
    let mut vias_cut_under_max = 0;
    // And 16.G's.
    let mut seen_16g = std::collections::BTreeMap::new();
    // And 16.H's: board lint's, those an edit judges in part.
    let mut seen_16h = std::collections::BTreeMap::new();
    // How the edits of 25.B's copper drawings and holes went.
    let mut unnetted = std::collections::BTreeMap::new();
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    for seed in 0..16u64 {
        // Half the seeds under inert scoped rules (ryueda 16.A), so live
        // edits are judged through scoped resolution and the matrix.
        // Every third seed shows designators under rules with openings and
        // silk (ryueda 16.B), so part moves carry them, with fixes.
        let spec = board_gen::Spec {
            scoped: seed % 2 == 1,
            designators: seed % 3 == 0,
            // And every third but one under 16.C's plane rules: stated
            // spokes, a plane clearance, a least neck and a return path.
            rules: match seed % 3 {
                0 => Some(serde_json::json!({"defaults": {
                "mask": {"expansion_nm": 20000}, "via_mask": "untented", "silk_to_silk_nm": 100000}})),
                1 => Some(serde_json::json!({"defaults": {
                "connect": {"spokes": 3, "angle": 45}, "plane_clearance_nm": 250000,
                "plane_neck_min_nm": 200000, "return_path": "warning"}})),
                // And the rest under 16.D's: a layer pair, a wider least
                // sliver, a longer straight run out of pads, and an SMD
                // capacitor's plane distance on every part.
                _ => Some(serde_json::json!({"defaults": {
                "layer_pairs": [["top", "bottom"]], "copper_sliver_min_nm": 200000,
                "smd_to_corner_nm": 400000, "smd_to_plane_max_nm": 3000000}})),
            },
            // ryueda 16.E: every fourth seed but one has its parts made
            // open solder jumpers bridged by their footprint's copper, so
            // jumper states set and cleared reach DRC.
            fault: (seed % 4 == 3).then_some(board_gen::Fault::OpenJumperBridged),
            // ryueda 25.A: every third seed's vias leave unused copper out
            // (one of them removing even the ends), so live edits on a
            // board that flashes take the edit path and must still say
            // what a rebuild says.
            unused: if seed == 4 {
                Some("remove")
            } else if seed % 3 == 1 {
                Some("remove_keep_ends")
            } else {
                None
            },
            ..board_gen::seeded_multilayer(seed)
        };
        // And every fourth seed but two places parts under 16.E's rules:
        // a spacing wider than a row's gap, turns of 0° or 180° only, the
        // top side only.
        let spec = if seed % 4 == 2 {
            let mut r = spec.rules.clone().unwrap_or_else(|| serde_json::json!({}));
            r["defaults"]["component_spacing"] = serde_json::json!(
                {"side_nm": 1_600_000, "end_nm": 1_600_000, "side_end_nm": 1_600_000});
            r["defaults"]["orientations"] = serde_json::json!([0, 180_000]);
            r["defaults"]["sides"] = serde_json::json!(["top"]);
            board_gen::Spec {
                rules: Some(r),
                ..spec
            }
        } else {
            spec
        };
        // And every fourth seed but three routes under 16.F's rules: two
        // vias a net, 90° corners, a parallel run (within 1.5 mm, which
        // the rows' gap clears but a shifted track may not), a via stub,
        // a creepage over the pads' gap and the outer layers only.
        let routed = seed % 4 == 1;
        let spec = if routed {
            let mut r = spec.rules.clone().unwrap_or_else(|| serde_json::json!({}));
            let d = &mut r["defaults"];
            d["vias_max"] = serde_json::json!(2);
            d["corners"] = serde_json::json!({"style": "90"});
            d["parallel"] = serde_json::json!([{"gap_nm": 1_500_000, "length_max_nm": 500_000}]);
            d["via_stub_max_nm"] = serde_json::json!(100_000);
            d["creepage_nm"] = serde_json::json!(450_000);
            d["layers_allowed"] = serde_json::json!(["top", "bottom"]);
            // ryueda 16.G: vias are test points, each too small, every
            // net needing one and holding at most one, so vias added,
            // moved and cut move all three codes.
            d["testpoint_pads"] = serde_json::json!({"kind": "via"});
            d["testpoint"] = serde_json::json!({"size_min_nm": 700_000});
            d["testpoint_required"] = serde_json::json!("one");
            d["testpoint_max"] = serde_json::json!(1);
            board_gen::Spec {
                rules: Some(r),
                ..spec
            }
        } else {
            spec
        };
        // And every fourth seed lets tracks into SMD pads at any angle
        // (ryueda 16.H), so the entries lint finds aren't DRC's.
        let spec = if seed % 4 == 0 {
            let mut r = spec.rules.clone().unwrap_or_else(|| serde_json::json!({}));
            r["defaults"]["smd_entry"] =
                serde_json::json!({"sides": "any", "corners": "allow", "angle": "any"});
            board_gen::Spec {
                rules: Some(r),
                ..spec
            }
        } else {
            spec
        };
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let mut files = board_gen::files(d.path());
        // Every fourth seed's parts cut the board (ryueda 9.A): a small
        // edge rect between the 0402's pads, so moved parts move holes,
        // and parts moved onto each other join theirs.
        if seed.is_multiple_of(4) {
            let path = "library/footprints/r_0402.json".to_owned();
            let mut f: serde_json::Value = serde_json::from_slice(&files[&path]).unwrap();
            f["graphics"]["e1"] = serde_json::json!({"layer": "edge", "type": "rect",
                "start": [-100_000, -100_000], "end": [100_000, 100_000], "width_nm": 50_000});
            let text = ryueda::canonical::to_string(&f);
            std::fs::write(d.path().join(&path), &text).unwrap();
            files.insert(path, text.into_bytes());
        }
        let load = |f: &std::collections::BTreeMap<String, Vec<u8>>| {
            ryueda::project::Project::load_from(
                d.path(),
                f,
                &Default::default(),
                &ryueda::pin::NoPins,
            )
            .unwrap()
        };
        let p = load(&files);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let mut carried = p.clone();
        let mut history = vec![files.clone()];
        let mut last = said(live.check());
        let mut r = seed;
        for step in 0..12u32 {
            // A dry write (ryueda 8.A) every third step: an edit judged
            // on a fork leaves the kept state and the files as they were,
            // and the fork says what a rebuild of the edit says.
            if step.is_multiple_of(3) {
                let before = said(live.check());
                let kept = files.clone();
                let mut dry = files.clone();
                let mut rr = r ^ 0x6472_7920;
                board_gen::edit(&mut dry, &spec, board_gen::next(&mut rr) % 8, &mut rr);
                let pd = load(&dry);
                let mut fork = live.fork();
                fork.update(&pd, &pd.boards[&id]).unwrap();
                let fresh = ryueda::board::drc::check(&pd, &pd.boards[&id]).unwrap();
                assert_eq!(
                    said(fork.check()),
                    said(&fresh),
                    "seed {seed} step {step}: dry"
                );
                assert_eq!(said(live.check()), before, "seed {seed} step {step}: kept");
                assert_eq!(files, kept, "seed {seed} step {step}: files");
            }
            let before = files.clone();
            // Kinds 8 and 9 are what a shove, a drag and a via move write
            // (ryueda 8.B); 12 and 13 move a pour's islands and open a net
            // (ryueda 21.C: the kept view, compare and measures).
            // Kind 11 renames a net (ryueda 18.B): the carried pieces
            // must not keep the old names in the findings. Kind 14 adds a
            // stub off a track (ryueda 16.D's antennae, angles and pads).
            // Kind 15 flips a part, adds, moves or deletes a room, or sets
            // a jumper's state (ryueda 16.E).
            let mut renamed = false;
            match board_gen::next(&mut r) % 16 {
                10 if history.len() > 1 => {
                    history.pop();
                    files = history.last().unwrap().clone();
                }
                11 => {
                    board_gen::edit(&mut files, &spec, 11, &mut r);
                    history.push(files.clone());
                    renamed = true;
                }
                k => {
                    let kind = if k >= 12 { k } else { k.min(9) };
                    board_gen::edit(&mut files, &spec, kind, &mut r);
                    history.push(files.clone());
                }
            }
            // Carried as a session carries it (ryueda 21.B), so the kept
            // pieces take their carried path.
            let p = carry(&carried, &before, &files, &Default::default());
            assert_eq!(
                format!("{p:#?}"),
                format!("{:#?}", load(&files)),
                "seed {seed} step {step}: carried"
            );
            carried = p.clone();
            let b = &p.boards[&id];
            let update = live.update(&p, b).unwrap();
            if spec.unused.is_some() {
                *flashing_how.entry(format!("{update:?}")).or_insert(0) += 1;
            }
            *how.entry(format!("{update:?}")).or_insert(0) += 1;
            let fresh = ryueda::board::drc::check(&p, b).unwrap();
            let vias = |f: &std::collections::BTreeMap<String, Vec<u8>>| {
                f.keys()
                    .filter(|k| k.starts_with("boards/main/vias/"))
                    .count()
            };
            if routed && vias(&files) < vias(&before) {
                vias_cut_under_max += 1;
            }
            for f in &fresh.findings {
                let code = serde_json::to_value(f.code).unwrap();
                let code = code.as_str().unwrap().to_owned();
                if [
                    "copper_acute_angle",
                    "copper_antenna",
                    "copper_sliver",
                    "smd_to_corner",
                    "smd_entry",
                    "smd_neck",
                ]
                .contains(&code.as_str())
                {
                    *seen_16d.entry(code).or_insert(0) += 1;
                } else if [
                    "drc_component_spacing",
                    "placement_orientation",
                    "placement_side",
                    "room_outside",
                    "room_intruder",
                    "drc_under_part",
                    "jumper_state_mismatch",
                ]
                .contains(&code.as_str())
                {
                    *seen_16e.entry(code).or_insert(0) += 1;
                } else if [
                    "route_layer",
                    "route_via_count",
                    "route_corner",
                    "route_parallel",
                    "via_stub",
                    "drc_creepage",
                ]
                .contains(&code.as_str())
                {
                    *seen_16f.entry(code).or_insert(0) += 1;
                } else if ["testpoint_style", "testpoint_missing", "testpoint_extra"]
                    .contains(&code.as_str())
                {
                    *seen_16g.entry(code).or_insert(0) += 1;
                }
            }
            for f in &fresh.lint {
                *seen_16h.entry(format!("{:?}", f.code)).or_insert(0) += 1;
            }
            let now = said(&fresh);
            assert_eq!(said(live.check()), now, "seed {seed} step {step}");
            // A rename moves no copper, so what the check says moves
            // only when a finding names the renamed net.
            if renamed && now != last {
                renames_named += 1;
            }
            last = now;
            // ryueda 16.H: every fourth step, what lint judges by net or
            // by reference, on a stream of its own.
            if step % 4 == 1 {
                let before = files.clone();
                let mut rl = r ^ 0x6c69_6e74;
                board_gen::edit(&mut files, &spec, 16, &mut rl);
                history.push(files.clone());
                let p = carry(&carried, &before, &files, &Default::default());
                carried = p.clone();
                let b = &p.boards[&id];
                live.update(&p, b).unwrap();
                let fresh = ryueda::board::drc::check(&p, b).unwrap();
                for f in &fresh.lint {
                    *seen_16h.entry(format!("{:?}", f.code)).or_insert(0) += 1;
                }
                last = said(&fresh);
                assert_eq!(said(live.check()), last, "seed {seed} step {step}: lint's");
            }
            // And what a rule may read besides copper and parts: holes, the
            // stackup, the rules, lint's settings and files deleted by hand,
            // three in a row on a stream of its own. Taken back after, so
            // the sequences above stay on the board they were on.
            if step % 4 == 2 {
                let kept = files.clone();
                let mut ro = r ^ 0x6f74_6865;
                for k in 0..4 {
                    let before = files.clone();
                    if k < 3 {
                        board_gen::edit(&mut files, &spec, 17, &mut ro);
                    } else {
                        files = kept.clone();
                    }
                    let p = carry(&carried, &before, &files, &Default::default());
                    carried = p.clone();
                    let b = &p.boards[&id];
                    live.update(&p, b).unwrap();
                    let fresh = ryueda::board::drc::check(&p, b).unwrap();
                    last = said(&fresh);
                    assert_eq!(
                        said(live.check()),
                        last,
                        "seed {seed} step {step}: other edit {k}"
                    );
                }
            }
            // And ryueda 25.B's copper of no net: drawings on copper, and
            // plated holes tented or with no ring, taken back likewise.
            if step % 4 == 0 {
                let kept = files.clone();
                let mut ru = r ^ 0x756e_6e65;
                for k in 0..4 {
                    let before = files.clone();
                    if k < 3 {
                        board_gen::edit(&mut files, &spec, 18, &mut ru);
                    } else {
                        files = kept.clone();
                    }
                    let p = carry(&carried, &before, &files, &Default::default());
                    carried = p.clone();
                    let b = &p.boards[&id];
                    // Each such file is one the board takes.
                    let own = |f: &ryueda::fault::Fault| {
                        let at = f.error.details["path"].as_str().unwrap_or("").to_owned();
                        at.contains("/drawings/art") || at.contains("/holes/bore")
                    };
                    assert!(!b.faults().iter().any(own), "{:?}", b.faults());
                    let how = live.update(&p, b).unwrap();
                    let has = |d: &str| files.keys().any(|f| f.contains(d));
                    for d in ["/drawings/art", "/holes/bore"] {
                        *unnetted.entry((d, format!("{how:?}"))).or_insert(0) +=
                            usize::from(has(d));
                    }
                    let fresh = ryueda::board::drc::check(&p, b).unwrap();
                    last = said(&fresh);
                    assert_eq!(
                        said(live.check()),
                        last,
                        "seed {seed} step {step}: copper of no net {k}"
                    );
                }
            }
            // ryueda 15.B: every fourth step, a via's or track's net
            // changed alone (the claim-only path), on a stream of its own
            // so the sequences above are as they were.
            if step % 4 == 3 {
                let before = files.clone();
                let mut rn = r ^ 0x6e65_7473;
                board_gen::edit(&mut files, &spec, 10, &mut rn);
                history.push(files.clone());
                let p = carry(&carried, &before, &files, &Default::default());
                carried = p.clone();
                let b = &p.boards[&id];
                live.update(&p, b).unwrap();
                let fresh = ryueda::board::drc::check(&p, b).unwrap();
                let now = said(&fresh);
                assert_eq!(
                    said(live.check()),
                    now,
                    "seed {seed} step {step}: a net changed"
                );
                // The next rename is judged against what the check says
                // now, not before this re-net.
                last = now;
            }
        }
    }
    // Some rename must reach a finding's message, or the step proves
    // nothing about the names carried.
    assert!(renames_named > 0, "no renamed net named by a finding");
    println!("16.D codes after edits: {seen_16d:?}");
    println!("16.E codes after edits: {seen_16e:?}");
    println!("16.F codes after edits: {seen_16f:?}, vias cut under vias_max: {vias_cut_under_max}");
    println!("16.G codes after edits: {seen_16g:?}");
    println!("16.H codes after edits: {seen_16h:?}");
    println!("25.B's copper of no net after edits: {unnetted:?}");
    for d in ["/drawings/art", "/holes/bore"] {
        let n = unnetted.get(&(d, "Edited".to_owned())).copied();
        assert!(n.is_some_and(|n| n > 0), "no {d} edited live: {unnetted:?}");
    }
    for code in [
        Code::PcbDetour,
        Code::PcbBends,
        Code::PcbJog,
        Code::PcbRightAngle,
        Code::PcbDesignatorFar,
        Code::PcbOffaxisEntry,
        Code::PcbViaNearPad,
    ] {
        assert!(
            seen_16h.contains_key(&format!("{code:?}")),
            "no {code:?} after an edit: {seen_16h:?}"
        );
    }
    for code in ["testpoint_style", "testpoint_missing", "testpoint_extra"] {
        assert!(
            seen_16g.contains_key(code),
            "no {code} after an edit: {seen_16g:?}"
        );
    }
    for code in [
        "route_layer",
        "route_via_count",
        "route_corner",
        "route_parallel",
        "via_stub",
        "drc_creepage",
    ] {
        assert!(
            seen_16f.contains_key(code),
            "no {code} after an edit: {seen_16f:?}"
        );
    }
    assert!(
        vias_cut_under_max > 0,
        "no via deletion judged under vias_max"
    );
    for code in [
        "drc_component_spacing",
        "placement_orientation",
        "placement_side",
        "drc_under_part",
        "jumper_state_mismatch",
    ] {
        assert!(
            seen_16e.contains_key(code),
            "no {code} after an edit: {seen_16e:?}"
        );
    }
    assert!(
        ["room_outside", "room_intruder"]
            .iter()
            .any(|c| seen_16e.contains_key(*c)),
        "no room finding after an edit: {seen_16e:?}"
    );
    for code in ["copper_acute_angle", "copper_antenna", "copper_sliver"] {
        assert!(
            seen_16d.contains_key(code),
            "no {code} after an edit: {seen_16d:?}"
        );
    }
    assert!(
        ["smd_to_corner", "smd_entry", "smd_neck"]
            .iter()
            .any(|c| seen_16d.contains_key(*c)),
        "no SMD pad finding after an edit: {seen_16d:?}"
    );
    // The property is of the edit path: most steps must take it.
    let edited = how
        .get(&format!("{:?}", Update::Edited))
        .copied()
        .unwrap_or(0);
    println!("updates: {how:?}");
    assert!(edited * 2 > 16 * 12, "{how:?}");
    // ryueda 25.A: boards that flash take the edit path too.
    println!("updates on boards that flash: {flashing_how:?}");
    assert!(
        flashing_how
            .get(&format!("{:?}", Update::Edited))
            .is_some_and(|n| *n > 0),
        "{flashing_how:?}"
    );

    // Holes added, moved and deleted through clusters of overlapping ones
    // (#1358): a cluster is judged whole, so a hole that bridges two
    // clusters, leaves one or joins one changes findings that name only
    // holes the edit never touched.
    let hole = |files: &mut std::collections::BTreeMap<String, Vec<u8>>,
                name: &str,
                at: Option<(i64, i64)>| {
        let rel = format!("boards/main/holes/{name}.json");
        let Some((x, y)) = at else {
            files.remove(&rel);
            return;
        };
        let mut v = serde_json::json!({"at": [x, y], "drill_nm": 1_000_000});
        v["format"] = serde_json::json!(ryueda::conn::format_of("ryueda.hole", &v));
        v["kind"] = serde_json::json!("ryueda.hole");
        files.insert(rel, ryueda::canonical::to_string(&v).into_bytes());
    };
    // In the outline's left margin, clear of every part's copper (the
    // chain is of holes and holes alone; a hole cutting copper is #1745).
    const MM: i64 = 1_000_000;
    let at = |k: f64| Some((900_000, MM + (k * 800_000.0) as i64));
    #[allow(clippy::type_complexity)]
    let chain: &[&[(&str, Option<(i64, i64)>)]] = &[
        // h1-h2-h3 one cluster, h2 the bridge; h5-h6 a second, apart.
        &[("h1", at(0.0)), ("h2", at(1.0)), ("h3", at(2.0))],
        &[("h5", at(5.0)), ("h6", at(6.0))],
        // The bridge deleted: h1 and h3 are no longer one cluster.
        &[("h2", None)],
        // Put back, then moved off between the clusters, near both.
        &[("h2", at(1.0))],
        &[("h2", at(3.5))],
        // A hole joining h3 and h2, and one growing the second cluster.
        &[("h4", at(3.0))],
        &[("h7", at(7.0))],
        // A hole joining the two clusters, then h2 back as h1's bridge.
        &[("h8", at(4.0))],
        &[("h2", at(1.0))],
        &[("h8", None), ("h4", None)],
    ];
    for seed in 0..4u64 {
        let spec = board_gen::seeded_multilayer(seed);
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let mut files = board_gen::files(d.path());
        let load = |f: &std::collections::BTreeMap<String, Vec<u8>>| {
            ryueda::project::Project::load_from(
                d.path(),
                f,
                &Default::default(),
                &ryueda::pin::NoPins,
            )
            .unwrap()
        };
        let p = load(&files);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        for (step, edits) in chain.iter().enumerate() {
            for (name, at) in *edits {
                hole(&mut files, name, *at);
            }
            let p = load(&files);
            let b = &p.boards[&id];
            live.update(&p, b).unwrap();
            let fresh = ryueda::board::drc::check(&p, b).unwrap();
            assert_eq!(
                said(live.check()),
                said(&fresh),
                "holes: seed {seed} step {step}"
            );
            // Clear of copper: no chain hole's wall is near any.
            assert!(
                fresh
                    .findings
                    .iter()
                    .filter(|f| f.code == Code::DrcHoleClearance)
                    .all(|f| !f.refs.iter().any(|r| r.contains(":hole/h"))),
                "seed {seed} step {step}: a chain hole is near copper"
            );
        }
    }
}

/// The same seeded multilayer boards and edits, written to disk: after
/// every step, the scene a session kept through the edits (its flattened
/// shapes reused) is the scene a new session over the same files answers
/// (ryueda 14.A).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded edit sequences")]
fn the_scene_equals_a_rebuild_after_every_edit() {
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let sync = |dir: &std::path::Path,
                old: &std::collections::BTreeMap<String, Vec<u8>>,
                new: &std::collections::BTreeMap<String, Vec<u8>>| {
        for rel in old.keys().filter(|k| !new.contains_key(*k)) {
            std::fs::remove_file(dir.join(rel)).unwrap();
        }
        for (rel, bytes) in new.iter().filter(|(k, v)| old.get(*k) != Some(*v)) {
            let path = dir.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
    };
    let mut moved = 0;
    for seed in 0..8u64 {
        let spec = board_gen::seeded_multilayer(seed);
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let mut files = board_gen::files(d.path());
        let mut kept = ryueda::session::Session::open(d.path()).unwrap();
        let mut last = ryueda::board::scene::answer(&mut kept, &id, &Default::default()).unwrap();
        assert!(
            !last["owners"].as_array().unwrap().is_empty(),
            "seed {seed}"
        );
        let mut history = vec![files.clone()];
        let mut r = seed;
        for step in 0..8 {
            let before = files.clone();
            match board_gen::next(&mut r) % 9 {
                8 if history.len() > 1 => {
                    history.pop();
                    files = history.last().unwrap().clone();
                }
                k => {
                    board_gen::edit(&mut files, &spec, k.min(7), &mut r);
                    history.push(files.clone());
                }
            }
            sync(d.path(), &before, &files);
            kept.refresh_changes().unwrap();
            let got = ryueda::board::scene::answer(&mut kept, &id, &Default::default()).unwrap();
            let mut fresh = ryueda::session::Session::open(d.path()).unwrap();
            let want = ryueda::board::scene::answer(&mut fresh, &id, &Default::default()).unwrap();
            assert_eq!(got, want, "seed {seed} step {step}");
            moved += usize::from(got["owners"] != last["owners"]);
            last = got;
        }
    }
    // The property is of scenes that change: most steps must move one.
    assert!(moved * 2 > 8 * 8, "{moved} of 64 steps moved the scene");
}

/// Design 924's scale board (ryueda 7.E) at a tenth of its parts: its
/// planes and pours fill, and nothing is found but starved thermals,
/// empty fills, and tracks that meet a pad or via off its centre (22.B's
/// interchange warning: the generator ends its tracks at pad edges).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: a 500-part board with planes"
)]
fn scale_boards_are_clean_at_a_tenth() {
    let spec = Spec {
        channels: 5,
        ..Spec::scale()
    };
    let c = check_all(&spec);
    assert!(
        c.findings.iter().all(|f| matches!(
            f.code,
            Code::PourThermalStarved | Code::PourEmpty | Code::DrcConnectOffCentre
        )),
        "{:?}",
        &c.findings[..c.findings.len().min(5)]
    );
    assert_eq!(c.shapes.pours.len(), 4);
    for f in &c.shapes.pours {
        assert!(
            !f.regions.is_empty(),
            "pour {} on layer {} fills nothing",
            f.id,
            f.layer
        );
    }
}

/// A review of 7.E's case: a component added to the schematic, on nets
/// the board already has, and placed nowhere, changes no board file and
/// no piece; the kept state still finds it unplaced, as a rebuild does,
/// and loses the finding when it goes.
#[test]
fn a_design_only_edit_is_judged_as_a_rebuild() {
    use ryueda::board::live::{Live, said};
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let spec = board_gen::seeded(0);
    let d = tempfile::tempdir().unwrap();
    board_gen::write(d.path(), &spec);
    let mut files = board_gen::files(d.path());
    let load = |f: &std::collections::BTreeMap<String, Vec<u8>>| {
        ryueda::project::Project::load_from(d.path(), f, &Default::default(), &ryueda::pin::NoPins)
            .unwrap()
    };
    let p = load(&files);
    let mut live = Live::build(&p, &p.boards[&id]).unwrap();
    let unplaced = |c: &drc::BoardCheck| {
        c.findings
            .iter()
            .filter(|f| f.code == Code::BoardUnplaced)
            .count()
    };
    let before = unplaced(live.check());
    let mut r = 7u64;
    // Kind 7 adds an extra component on n1 when there is none.
    board_gen::edit(&mut files, &spec, 7, &mut r);
    assert!(
        files
            .keys()
            .any(|k| k.starts_with("blocks/ch/components/x"))
    );
    let p2 = load(&files);
    let b = &p2.boards[&id];
    live.update(&p2, b).unwrap();
    let fresh = drc::check(&p2, b).unwrap();
    assert!(
        unplaced(&fresh) > before,
        "the rebuild finds the new part unplaced"
    );
    assert_eq!(unplaced(live.check()), unplaced(&fresh));
    assert_eq!(said(live.check()), said(&fresh));
    // And removed again.
    board_gen::edit(&mut files, &spec, 7, &mut r);
    let p3 = load(&files);
    let b = &p3.boards[&id];
    live.update(&p3, b).unwrap();
    assert_eq!(unplaced(live.check()), before);
    assert_eq!(said(live.check()), said(&drc::check(&p3, b).unwrap()));
}

/// A net renamed in the design (ryueda 18.B) changes no board file and no
/// piece, but findings name nets: the kept state names the net by its new
/// name, as a rebuild does, on every seeded board where a finding names
/// one. A track is removed first so each board has `net_open` findings.
#[test]
fn a_renamed_net_is_named_as_a_rebuild_names_it() {
    use ryueda::board::live::{Live, said};
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let mut renamed = 0;
    for seed in 0..4u64 {
        let spec = board_gen::seeded(seed);
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let mut files = board_gen::files(d.path());
        let load = |f: &std::collections::BTreeMap<String, Vec<u8>>| {
            ryueda::project::Project::load_from(
                d.path(),
                f,
                &Default::default(),
                &ryueda::pin::NoPins,
            )
            .unwrap()
        };
        let mut r = seed;
        board_gen::edit(&mut files, &spec, 2, &mut r);
        let p = load(&files);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        // The net a finding names, and the file that names it.
        let Some(name) = live.check().findings.iter().find_map(|f| {
            f.details
                .get("net_name")
                .and_then(|n| n.as_str())
                .map(str::to_owned)
        }) else {
            continue;
        };
        let leaf = name.rsplit('/').next().unwrap().to_owned();
        let Some(file) = files
            .iter()
            .find(|(k, v)| {
                k.contains("/nets/")
                    && serde_json::from_slice::<serde_json::Value>(v).unwrap()["name"] == *leaf
            })
            .map(|(k, _)| k.clone())
        else {
            continue;
        };
        let mut v: serde_json::Value = serde_json::from_slice(&files[&file]).unwrap();
        v["name"] = serde_json::json!(format!("{leaf}_RENAMED"));
        files.insert(file, ryueda::canonical::to_string(&v).into_bytes());
        let p2 = load(&files);
        let b = &p2.boards[&id];
        live.update(&p2, b).unwrap();
        let fresh = drc::check(&p2, b).unwrap();
        assert!(
            said(&fresh).contains("_RENAMED"),
            "seed {seed}: the rebuild names the new name"
        );
        assert_eq!(said(live.check()), said(&fresh), "seed {seed}");
        renamed += 1;
    }
    assert!(renamed > 0, "no seeded board's finding named a net");
}

/// Routes add no DRC error (ryueda 8.A): on 16 seeded boards of two and
/// four layers, one track deleted, each open connection routed with
/// `board route --connection ratsnest:<net>:0` in walkaround either is
/// refused with a route code or adds no error but `net_open`.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards routed")]
fn routes_add_no_drc_error() {
    use serde_json::json;
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let (mut boards, mut routed, mut refused) = (0, 0, 0);
    for seed in 0..64u64 {
        if boards == 16 {
            break;
        }
        let spec = board_gen::seeded_multilayer(seed);
        if spec.layers > 4 {
            continue;
        }
        boards += 1;
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let tracks = d.path().join("boards/main/tracks");
        let mut names: Vec<_> = std::fs::read_dir(&tracks)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        names.sort();
        let gone = &names[(seed as usize * 7) % names.len()];
        std::fs::remove_file(gone).unwrap();
        let mut s = ryueda::session::Session::open(d.path()).unwrap();
        let opens: Vec<String> = s
            .board_check(&id)
            .unwrap()
            .conn
            .report
            .opens
            .iter()
            .map(|o| o.net.clone())
            .collect();
        assert!(
            !opens.is_empty(),
            "seed {seed}: deleting {gone:?} opened nothing"
        );
        for net in opens {
            let errors = |s: &mut ryueda::session::Session| -> std::collections::BTreeSet<String> {
                s.board_check(&id)
                    .unwrap()
                    .findings
                    .iter()
                    .filter(|f| f.is_error())
                    .map(|f| f.id.clone())
                    .collect()
            };
            let before = errors(&mut s);
            let ask = json!({"net": net, "connection": format!("ratsnest:{net}:0"), "mode": "walkaround"});
            match ryueda::board::routecmd::route(&mut s, "main", &ask, None) {
                Ok(_) => {
                    routed += 1;
                    let c = s.board_check(&id).unwrap();
                    let added: Vec<_> = c
                        .findings
                        .iter()
                        .filter(|f| f.is_error() && !before.contains(&f.id))
                        .filter(|f| !matches!(f.code, Code::NetOpen | Code::CopperDangling))
                        .collect();
                    assert!(added.is_empty(), "seed {seed} net {net}: {added:?}");
                    // The certificate's checked state, kept as the write's
                    // (review of 8.A), says what a rebuild from disk says.
                    let disk = ryueda::project::Project::load(d.path()).unwrap();
                    let fresh = drc::check(&disk, &disk.boards[&id]).unwrap();
                    assert_eq!(
                        ryueda::board::live::said(&c),
                        ryueda::board::live::said(&fresh),
                        "seed {seed} net {net}: kept vs rebuilt"
                    );
                }
                Err(e) => {
                    refused += 1;
                    // Ends sharing no copper layer need a via the agent
                    // gives where no search runs: the ask, not the router,
                    // is short. A search that found none is route_blocked
                    // (ryueda 24.A).
                    let needs_a_via =
                        e.code == Code::InvalidParam && e.message.contains("add a via step");
                    assert!(
                        needs_a_via
                            || matches!(
                                e.code,
                                Code::RouteBlocked
                                    | Code::RouteAmbiguous
                                    | Code::RouteNoRoom
                                    | Code::RouteNetMismatch
                            ),
                        "seed {seed} net {net}: {e:?}"
                    );
                }
            }
        }
    }
    println!("{boards} boards: {routed} routed, {refused} refused");
    assert_eq!(boards, 16);
    assert!(routed > 0, "{routed} routed, {refused} refused");
}

/// Under hole clearance rules of single nets, routes, shoves and via moves
/// add no DRC error (#2658, #2676): on seeded boards that start clean, half
/// the nets with a rule of their own and another net's via in or beside the
/// way, or its track by a pad that a new via is asked near. Each is done
/// and adds no error but `net_open`, or is refused.
#[test]
fn hole_rules_of_nets_are_kept_by_routes_and_moves() {
    use serde_json::{Value, json};
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let errors = |s: &mut ryueda::session::Session| -> std::collections::BTreeSet<String> {
        let c = s.board_check(&id).unwrap();
        (c.findings.iter())
            .filter(|f| f.is_error())
            .filter(|f| !matches!(f.code, Code::NetOpen | Code::CopperDangling))
            .map(|f| f.message.clone())
            .collect()
    };
    let read = |p: &std::path::Path| -> Value {
        serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
    };
    let (mut done, mut refused, mut shoved) = (0, 0, 0);
    for (seed, near) in (0..120u64).flat_map(|s| [(s, true), (s, false)]) {
        let spec = board_gen::seeded_multilayer(seed);
        if spec.layers > 4 {
            continue;
        }
        let mode = if near {
            "near"
        } else {
            ["walkaround", "shove", "move"][seed as usize % 3]
        };
        let mut state = seed ^ 0x686f_6c65 ^ u64::from(near) << 40;
        let mut rd = |n: u64| (board_gen::next(&mut state) % n) as i64;
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let b = d.path().join("boards/main");
        let names = |folder: &str| {
            let mut v: Vec<_> = (std::fs::read_dir(b.join(folder)).into_iter().flatten())
                .flatten()
                .map(|e| e.path())
                .collect();
            v.sort();
            v
        };
        let tracks = names("tracks");
        let net_of = |p: &std::path::PathBuf| read(p)["net"].as_str().unwrap().to_owned();
        let nets: std::collections::BTreeSet<String> = tracks.iter().map(net_of).collect();
        let mut scoped = serde_json::Map::new();
        for (i, n) in nets.iter().enumerate() {
            if rd(2) == 0 {
                let wide = 250_000 + rd(8) * 50_000;
                let rule =
                    json!({"priority": i, "scope": {"net": n}, "set": {"hole_clearance_nm": wide}});
                scoped.insert(format!("h{i}"), rule);
            }
        }
        let rules = json!({"format": 3, "kind": "ryueda.board-rules", "scoped": scoped});
        std::fs::write(b.join("rules.json"), ryueda::canonical::to_string(&rules)).unwrap();
        // What is routed or moved, and where another net's via goes.
        let vias = names("vias");
        let of = if mode == "move" { &vias } else { &tracks };
        if of.is_empty() {
            continue;
        }
        let it = &of[rd(of.len() as u64) as usize];
        let v = read(it);
        let n = |x: &Value| x.as_i64().unwrap();
        let others: Vec<&String> = nets.iter().filter(|x| v["net"] != ***x).collect();
        let mut ask = json!({});
        let theirs = others[rd(others.len() as u64) as usize];
        let at = if mode == "move" {
            let by = [500_000, -500_000][rd(2) as usize];
            ask = json!({"via": it.file_stem().unwrap().to_str(), "to": [v["at"][0], n(&v["at"][1]) + by]});
            [
                n(&v["at"][0]) + (rd(13) - 6) * 100_000,
                n(&v["at"][1]) + by.signum() * (rd(9) + 9) * 100_000,
            ]
        } else if mode == "near" {
            // Its track on the bottom, under or beside the pad.
            let (pad, at) = {
                let mut s = ryueda::session::Session::open(d.path()).unwrap();
                let c = s.board_check(&id).unwrap();
                let pads: Vec<_> = (c.shapes.pads.iter())
                    .filter(|p| p.net.as_ref().is_some_and(|n| n != theirs))
                    .collect();
                let p = pads[rd(pads.len() as u64) as usize];
                (p.reference.clone(), p.at)
            };
            let y = at.y + (rd(7) + 4) * [100_000, -100_000][rd(2) as usize];
            let t = json!({"format": 1, "kind": "ryueda.track", "layer": "bottom", "net": theirs,
                "width_nm": 200_000, "points": [[at.x - 3_000_000, y], [at.x + 3_000_000, y]]});
            std::fs::write(b.join("tracks/zz.json"), ryueda::canonical::to_string(&t)).unwrap();
            ask = json!({"from": pad, "to": [at.x + 2_000_000, at.y + 2_500_000], "layer": "top",
                "steps": [{"via": format!("near:{pad}"), "to_layer": "bottom"}]});
            [0, 0]
        } else {
            std::fs::remove_file(it).unwrap();
            let (p, q) = (&v["points"][0], &v["points"][1]);
            let mut at = [(n(&p[0]) + n(&q[0])) / 2, (n(&p[1]) + n(&q[1])) / 2];
            at[usize::from(p[1] == q[1])] += (rd(25) - 12) * 100_000;
            at
        };
        let via = json!({"format": 1, "kind": "ryueda.via", "at": at, "diameter_nm": 600_000,
            "drill_nm": 300_000, "net": theirs});
        if mode != "near" {
            std::fs::create_dir_all(b.join("vias")).unwrap();
            std::fs::write(b.join("vias/zz.json"), ryueda::canonical::to_string(&via)).unwrap();
        }
        let mut s = ryueda::session::Session::open(d.path()).unwrap();
        if !errors(&mut s).is_empty() {
            continue;
        }
        let got = if mode == "move" {
            ryueda::board::routecmd::via_move(&mut s, "main", &ask, None)
        } else {
            if mode != "near" {
                let opens = s.board_check(&id).unwrap().conn.report.opens.clone();
                let net = &opens[0].net;
                ask = json!({"net": net, "connection": format!("ratsnest:{net}:0"), "mode": mode});
            }
            ryueda::board::routecmd::route(&mut s, "main", &ask, None)
        };
        match got {
            Ok(v) => {
                done += 1;
                shoved += usize::from(v.get("shoved").is_some());
                let after = errors(&mut s);
                assert!(after.is_empty(), "seed {seed} {mode} {ask}: {after:?}");
                if mode == "move" {
                    // Where it was asked for: what it pushed never pushes
                    // it back.
                    assert_eq!(v["via"]["now"]["at"], ask["to"], "seed {seed} {ask}");
                }
            }
            Err(e) => {
                refused += 1;
                let known = matches!(
                    e.code,
                    Code::RouteBlocked
                        | Code::RouteNoRoom
                        | Code::RouteCrosses
                        | Code::InvalidParam
                );
                assert!(known, "seed {seed} {mode} {ask}: {e:?}");
            }
        }
    }
    println!("{done} done, {shoved} of them by a shove, {refused} refused");
    assert!(done >= 60 && shoved >= 10, "{done} done, {shoved} shoved");
}

/// A via move that can't have its via where it was asked for is refused,
/// naming what holds it, and writes nothing. Here the via it pushes is held
/// by a track whose end can't move. It used to answer success with the via
/// 0.25 mm away (#2865). Without that track it goes where it was asked.
#[test]
fn a_via_move_held_by_what_it_pushes_is_refused() {
    use serde_json::{Value, json};
    for held in [true, false] {
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &board_gen::seeded_multilayer(42));
        let b = d.path().join("boards/main");
        let put = |file: &str, v: Value| {
            std::fs::write(b.join(file), ryueda::canonical::to_string(&v)).unwrap();
        };
        let via = json!({"format": 3, "kind": "ryueda.via", "at": [15_500_000, 3_000_000],
            "diameter_nm": 600_000, "drill_nm": 300_000, "net": "c0/n3", "unused": "remove"});
        put("vias/v2_m.json", via.clone());
        put(
            "vias/zz0.json",
            json!({"format": 1, "kind": "ryueda.via", "at": [16_150_000, 1_750_000],
                "diameter_nm": 900_000, "drill_nm": 300_000, "net": "c0/n1"}),
        );
        if held {
            put(
                "tracks/zz1.json",
                json!({"format": 1, "kind": "ryueda.track", "layer": "top", "net": "c0/n7",
                    "width_nm": 200_000, "points": [[16_150_000, 1_050_000], [17_650_000, 1_050_000]]}),
            );
        }
        put(
            "rules.json",
            json!({"format": 3, "kind": "ryueda.board-rules", "scoped": {"h0": {"priority": 0,
                "scope": {"not": {"net": "c0/n8"}}, "set": {"hole_clearance_nm": 350_000}}}}),
        );
        let mut s = ryueda::session::Session::open(d.path()).unwrap();
        let ask = json!({"via": "v2_m", "to": [15_800_000, 2_500_000]});
        let got = ryueda::board::routecmd::via_move(&mut s, "main", &ask, None);
        let file = std::fs::read(b.join("vias/v2_m.json")).unwrap();
        let now: Value = serde_json::from_slice(&file).unwrap();
        if held {
            let e = got.unwrap_err();
            assert_eq!(e.code, Code::RouteBlocked);
            assert_eq!(
                e.message,
                "a shove reaches main:track/zz1, which can't move"
            );
            assert_eq!(e.details["by"], "main:track/zz1");
            println!("{}", serde_json::to_string(&e.details).unwrap());
            assert_eq!(now, via);
        } else {
            assert_eq!(got.unwrap()["via"]["now"]["at"], ask["to"]);
            assert_eq!(now["at"], ask["to"]);
        }
    }
}

/// A search goes as short a way under a hole rule scoped by more than a net
/// as it does without one, where that way keeps the rule (#2865): the lanes
/// are as close, and a place the rule asks nothing of isn't dear. The last
/// board's short way breaks its rule, and the next is taken.
#[test]
fn a_scoped_hole_rule_makes_no_route_longer_than_it_must() {
    use serde_json::{Value, json};
    let track = |net: &str, points: Value| {
        json!({"format": 1, "kind": "ryueda.track", "layer": "bottom", "net": net,
            "width_nm": 200_000, "points": points})
    };
    let via = |net: &str, at: Value, d: i64, drill: i64| {
        json!({"format": 1, "kind": "ryueda.via", "at": at, "diameter_nm": d,
            "drill_nm": drill, "net": net})
    };
    let rule = |scope: Value, nm: i64| json!({"scope": scope, "set": {"hole_clearance_nm": nm}});
    let cases = [
        (
            376,
            "t16_2",
            "c1/n1",
            vec![rule(json!({"not": {"kind": "pad"}}), 700_000)],
            vec![track(
                "c1/n15",
                json!([[14_310_000, 11_800_000], [15_810_000, 11_800_000]]),
            )],
            815_866,
        ),
        (
            256,
            "t0_3",
            "c0/n1",
            vec![
                rule(json!({"kind": "hole"}), 700_000),
                rule(json!({"net": "c0/n1"}), 600_000),
            ],
            vec![
                track(
                    "c0/n12",
                    json!([[5_960_000, 4_200_000], [7_460_000, 4_200_000]]),
                ),
                track(
                    "c0/n5",
                    json!([[5_960_000, 1_800_000], [7_460_000, 1_800_000]]),
                ),
            ],
            934_406,
        ),
        (
            300,
            "t0_2",
            "c0/n1",
            vec![rule(json!({"not": {"kind": "hole"}}), 850_000)],
            vec![
                via("c0/n2", json!([6_240_000, 1_700_000]), 600_000, 300_000),
                via("c0/n6", json!([5_940_000, 4_600_000]), 450_000, 200_000),
            ],
            1_194_922,
        ),
        (
            184,
            "t8_0",
            "c0/n9",
            vec![rule(json!({"not": {"kind": "pad"}}), 650_000)],
            vec![
                json!({"format": 1, "kind": "ryueda.track", "layer": "top", "net": "c0/n4",
                "width_nm": 200_000, "points": [[6_810_000, 4_900_000], [6_810_000, 6_400_000]]}),
            ],
            3_134_214,
        ),
    ];
    for (seed, cut, net, rules, more, length) in cases {
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &board_gen::seeded_multilayer(seed));
        let b = d.path().join("boards/main");
        std::fs::remove_file(b.join(format!("tracks/{cut}.json"))).unwrap();
        let put = |file: String, v: &Value| {
            std::fs::create_dir_all(b.join(&file).parent().unwrap()).unwrap();
            std::fs::write(b.join(file), ryueda::canonical::to_string(v)).unwrap();
        };
        for (k, v) in more.iter().enumerate() {
            let kind = v["kind"].as_str().unwrap().trim_start_matches("ryueda.");
            put(format!("{kind}s/zz{k}.json"), v);
        }
        let mut scoped = serde_json::Map::new();
        for (k, mut r) in rules.into_iter().enumerate() {
            r["priority"] = json!(k);
            scoped.insert(format!("h{k}"), r);
        }
        put(
            "rules.json".into(),
            &json!({"format": 3, "kind": "ryueda.board-rules", "scoped": scoped}),
        );
        let mut s = ryueda::session::Session::open(d.path()).unwrap();
        let ask =
            json!({"net": net, "connection": format!("ratsnest:{net}:0"), "mode": "walkaround"});
        let made = ryueda::board::routecmd::route(&mut s, "main", &ask, None).unwrap();
        let long = made["length_nm"].as_object().unwrap().values();
        let long: i64 = long.filter_map(Value::as_i64).sum();
        assert_eq!(long, length, "{seed}: {}", made["searched"]);
        let id = ryueda::id::Id::parse("main", "board").unwrap();
        let near = (s.board_check(&id).unwrap().findings.iter())
            .filter(|f| f.code == Code::DrcHoleClearance)
            .count();
        assert_eq!(near, 0, "{seed}");
    }
}

/// What a written fanout's copper touches of its own net, beyond its
/// pad, its own via and stub, its target layer's pours and the pour
/// pieces on the pad's own islands: the owner's line (no autorouter) is that a
/// fanout joins nothing but pad → via → plane, so this is empty.
fn fanout_joins(c: &drc::BoardCheck, v: &serde_json::Value) -> Vec<String> {
    use ryueda::board::layout::Key;
    let copper = &c.conn.copper;
    let n = c.shapes.n();
    let mut out = Vec::new();
    for f in v["fanned"].as_array().unwrap() {
        let pad_ref = format!("main:{}", f["pad"].as_str().unwrap());
        let net = f["net"].as_str().unwrap();
        let vid = f["via"]["id"].as_str().unwrap().to_owned();
        let to = f["via"]["to_layer"].as_str().unwrap();
        let to = c
            .conn
            .built
            .layers
            .iter()
            .position(|l| *l == format!("copper.{to}"))
            .unwrap();
        let mut mine: Vec<Key> = (0..n as u8).map(|l| Key::Via(vid.clone(), l)).collect();
        mine.push(Key::ViaDrill(vid.clone()));
        for t in f["stub"]["tracks"].as_array().into_iter().flatten() {
            mine.push(Key::Track(t.as_str().unwrap().to_owned()));
        }
        let own_pour = |k: &Key| {
            matches!(k, Key::Pour { .. })
                && copper.item(k).and_then(|i| i.net.as_deref()) == Some(net)
        };
        let pd = c
            .shapes
            .pads
            .iter()
            .find(|p| p.reference == pad_ref)
            .unwrap();
        // The islands the pad is on: a pour piece on one of them is
        // already the pad's; another island of the same pour is not.
        let pad_islands: std::collections::BTreeSet<_> = (0..n)
            .filter(|&l| {
                (l == 0 && pd.top) || (l + 1 == n && pd.bottom) || (l > 0 && l + 1 < n && pd.inner)
            })
            .flat_map(|l| {
                drc::islands_of(
                    &c.conn,
                    &Key::Pad {
                        occ: pd.occurrence.clone(),
                        pad: pd.pad.clone(),
                        layer: l as u8,
                    },
                )
            })
            .collect();
        for k in &mine {
            let Some(b) = copper.bodies().body(k) else {
                continue;
            };
            let layer = c.conn.layer_of(k);
            for x in copper.bodies().near_body(layer, b, 0) {
                if mine.contains(&x.key)
                    || copper.item(&x.key).and_then(|i| i.net.as_deref()) != Some(net)
                    || c.conn.built.reference(&x.key) == pad_ref
                {
                    continue;
                }
                if own_pour(&x.key)
                    && (layer == to || !drc::islands_of(&c.conn, &x.key).is_disjoint(&pad_islands))
                {
                    continue;
                }
                out.push(format!(
                    "{pad_ref}: {} joins {}",
                    c.conn.built.reference(k),
                    c.conn.built.reference(&x.key)
                ));
            }
        }
    }
    out
}

/// Fanouts add no DRC error and join nothing (ryueda 17.C): on 16
/// seeded boards of two and four layers, every net's pads fanned out at
/// once; the even boards with every track and via deleted, the odd ones
/// partly routed (every other track and via kept, so a fanout's site or
/// stub may fall on its own net's copper). The dry run answers as the
/// write does (but for its IDs and `dry_run`); a write adds no error but
/// `net_open` and `copper_dangling`, its copper touches nothing of its
/// net but its pad and plane ([`fanout_joins`]), and its kept state says
/// what a rebuild from disk says; a refusal is `fanout_none`, every pad
/// under `left` with a code.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards fanned out")]
fn fanouts_add_no_drc_error() {
    use serde_json::{Value, json};
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let (mut boards, mut fanned, mut left, mut refused, mut partly) = (0, 0, 0, 0, 0);
    for seed in 0..64u64 {
        if boards == 16 {
            break;
        }
        let spec = board_gen::seeded_multilayer(seed);
        if spec.layers > 4 {
            continue;
        }
        boards += 1;
        let partial = boards % 2 == 0;
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        for folder in ["tracks", "vias"] {
            let dir = d.path().join("boards/main").join(folder);
            if !partial {
                let _ = std::fs::remove_dir_all(&dir);
                continue;
            }
            let mut files: Vec<_> = std::fs::read_dir(&dir)
                .map(|r| r.filter_map(|e| Some(e.ok()?.path())).collect())
                .unwrap_or_default();
            files.sort();
            for f in files.iter().skip(1).step_by(2) {
                std::fs::remove_file(f).unwrap();
            }
        }
        let mut s = ryueda::session::Session::open(d.path()).unwrap();
        let nets: std::collections::BTreeSet<String> = s
            .board_check(&id)
            .unwrap()
            .shapes
            .pads
            .iter()
            .filter_map(|p| p.net.clone())
            .collect();
        let ask = json!({"nets": nets});
        let errors = |s: &mut ryueda::session::Session| -> std::collections::BTreeSet<String> {
            s.board_check(&id)
                .unwrap()
                .findings
                .iter()
                .filter(|f| f.is_error())
                .map(|f| f.id.clone())
                .collect()
        };
        let before = errors(&mut s);
        // What an answer says but for its IDs: each pad's site, via and
        // stub length, and what was left.
        let said = |v: &Value| {
            let f: Vec<Value> = v["fanned"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| json!([f["pad"], f["site"], f["via"]["at"], f["stub"]["length_nm"]]))
                .collect();
            // The delta's findings by code and place: a fanned via's
            // antenna (ryueda 16.D) names the via, whose ID a dry run
            // makes afresh.
            let mut drc = v["drc"].clone();
            for k in ["added", "removed"] {
                if let Some(list) = v["drc"][k].as_array() {
                    let mut x: Vec<Value> = list
                        .iter()
                        .map(|f| json!([f["code"], f["details"]["at"]]))
                        .collect();
                    x.sort_by_key(|y| y.to_string());
                    drc[k] = json!(x);
                }
            }
            json!([f, v["left"], drc])
        };
        s.begin_dry();
        let dry = ryueda::board::fanoutcmd::fanout(&mut s, "main", &ask, None);
        s.end_dry();
        let got = ryueda::board::fanoutcmd::fanout(&mut s, "main", &ask, None);
        match (&dry, &got) {
            (Ok(a), Ok(b)) => assert_eq!(said(a), said(b), "seed {seed}: dry run against write"),
            (Err(a), Err(b)) => assert_eq!(a.code, b.code, "seed {seed}"),
            _ => panic!("seed {seed}: dry {dry:?} against write {got:?}"),
        }
        match got {
            Ok(v) => {
                fanned += v["fanned"].as_array().unwrap().len();
                left += v["left"].as_array().unwrap().len();
                let c = s.board_check(&id).unwrap();
                let added: Vec<_> = c
                    .findings
                    .iter()
                    .filter(|f| f.is_error() && !before.contains(&f.id))
                    .filter(|f| !matches!(f.code, Code::NetOpen | Code::CopperDangling))
                    .collect();
                assert!(added.is_empty(), "seed {seed}: {added:?}");
                let joins = fanout_joins(&c, &v);
                assert!(
                    joins.is_empty(),
                    "seed {seed} (partial {partial}): {joins:?}"
                );
                if partial {
                    partly += 1;
                }
                let disk = ryueda::project::Project::load(d.path()).unwrap();
                let fresh = drc::check(&disk, &disk.boards[&id]).unwrap();
                assert_eq!(
                    ryueda::board::live::said(&c),
                    ryueda::board::live::said(&fresh),
                    "seed {seed}: kept vs rebuilt"
                );
            }
            Err(e) => {
                refused += 1;
                assert_eq!(e.code, Code::FanoutNone, "seed {seed}: {e:?}");
                for l in e.details["left"].as_array().unwrap() {
                    assert!(l["code"].is_string(), "seed {seed}: {l}");
                }
            }
        }
    }
    println!(
        "{boards} boards: {fanned} pads fanned, {left} left, {refused} refused, {partly} partly routed written"
    );
    assert_eq!(boards, 16);
    assert!(fanned > 0, "{fanned} fanned");
    assert!(partly > 0, "no partly routed board was fanned");
}

/// Shoves, drags and via moves add no DRC error (ryueda 8.B): on 16
/// seeded boards of two and four layers, one track deleted, each open
/// connection routed in shove mode, then the first unlocked track
/// dragged 0.2 mm across and the first via moved 0.3 mm. Each either is
/// refused with a route code (or `invalid_param` for an item that can't
/// move) or adds no error but `net_open`, and the kept state says what a
/// rebuild from disk says.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards shoved")]
fn shoves_drags_and_via_moves_add_no_drc_error() {
    use serde_json::{Value, json};
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let (mut boards, mut wrote, mut refused) = (0, 0, 0);
    let mut kinds = std::collections::BTreeMap::new();
    for seed in 0..64u64 {
        if boards == 16 {
            break;
        }
        let spec = board_gen::seeded_multilayer(seed);
        if spec.layers > 4 {
            continue;
        }
        boards += 1;
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let dir = d.path().join("boards/main/tracks");
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        names.sort();
        std::fs::remove_file(&names[(seed as usize * 7) % names.len()]).unwrap();
        let mut s = ryueda::session::Session::open(d.path()).unwrap();
        let errors = |s: &mut ryueda::session::Session| -> std::collections::BTreeSet<String> {
            s.board_check(&id)
                .unwrap()
                .findings
                .iter()
                .filter(|f| f.is_error())
                .map(|f| f.id.clone())
                .collect()
        };
        let mut asks: Vec<(&str, Value)> = s
            .board_check(&id)
            .unwrap()
            .conn
            .report
            .opens
            .iter()
            .map(|o| {
                (
                    "route",
                    json!({"net": o.net, "connection": format!("ratsnest:{}:0", o.net)}),
                )
            })
            .collect();
        let read = |p: &std::path::Path| -> Value {
            serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
        };
        let mut tracks: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        tracks.sort();
        if let Some(t) = tracks.iter().find(|t| {
            let v = read(t);
            v["points"].as_array().is_some_and(|p| p.len() >= 2) && v["locked"] != true
        }) {
            let v = read(t);
            let p = &v["points"];
            let by = if p[0][1] == p[1][1] {
                json!([0, 200_000])
            } else {
                json!([200_000, 0])
            };
            let tid = t.file_stem().unwrap().to_string_lossy().into_owned();
            asks.push(("drag", json!({"track": tid, "segment": 0, "by": by})));
        }
        let vias = d.path().join("boards/main/vias");
        if let Ok(rd) = std::fs::read_dir(&vias) {
            let mut vs: Vec<_> = rd.flatten().map(|e| e.path()).collect();
            vs.sort();
            if let Some(v) = vs.first() {
                let at = read(v)["at"].clone();
                let vid = v.file_stem().unwrap().to_string_lossy().into_owned();
                asks.push((
                    "move",
                    json!({"via": vid, "to": [at[0].as_i64().unwrap() + 300_000, at[1]]}),
                ));
            }
        }
        for (kind, ask) in asks {
            let before = errors(&mut s);
            let got = match kind {
                "route" => ryueda::board::routecmd::route(&mut s, "main", &ask, None),
                "drag" => ryueda::board::routecmd::drag(&mut s, "main", &ask, None),
                _ => ryueda::board::routecmd::via_move(&mut s, "main", &ask, None),
            };
            match got {
                Ok(v) => {
                    wrote += 1;
                    *kinds.entry(kind).or_insert(0) += 1;
                    if v.get("shoved").is_some() {
                        *kinds.entry("with shoves").or_insert(0) += 1;
                    }
                    let c = s.board_check(&id).unwrap();
                    let added: Vec<_> = c
                        .findings
                        .iter()
                        .filter(|f| f.is_error() && !before.contains(&f.id))
                        .filter(|f| !matches!(f.code, Code::NetOpen | Code::CopperDangling))
                        .collect();
                    assert!(added.is_empty(), "seed {seed} {kind} {ask}: {added:?}");
                    let disk = ryueda::project::Project::load(d.path()).unwrap();
                    let fresh = drc::check(&disk, &disk.boards[&id]).unwrap();
                    assert_eq!(
                        ryueda::board::live::said(&c),
                        ryueda::board::live::said(&fresh),
                        "seed {seed} {kind}: kept vs rebuilt"
                    );
                }
                Err(e) => {
                    refused += 1;
                    assert!(
                        matches!(
                            e.code,
                            Code::RouteBlocked
                                | Code::RouteAmbiguous
                                | Code::RouteNoRoom
                                | Code::RouteNetMismatch
                                | Code::RouteCrosses
                                | Code::InvalidParam
                        ),
                        "seed {seed} {kind} {ask}: {e:?}"
                    );
                }
            }
        }
    }
    println!("{boards} boards: {wrote} written {kinds:?}, {refused} refused");
    assert_eq!(boards, 16);
    assert!(wrote >= 8, "{wrote} written, {refused} refused");
}

/// Pours in waves equal the sequential fill (ryueda 8.B, #1189): on 16
/// seeded multilayer boards, the board's pours filled in waves on one
/// thread and on eight give the polygons, regions, places, islands and
/// thermals of the fill in order, and an error bound no larger.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards filled")]
fn parallel_pours_equal_sequential() {
    use ryueda::board::pour::{PourInfo, fill_all, fill_in_order};
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let mut filled = 0;
    for seed in 0..16u64 {
        let spec = board_gen::seeded_multilayer(seed);
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        // Pours of the board's nets: seeded rectangles at seeded
        // priorities on the top and bottom, some meeting, some apart,
        // and a plane on the bottom.
        let tracks = d.path().join("boards/main/tracks");
        let mut nets: Vec<String> = std::fs::read_dir(&tracks)
            .unwrap()
            .flatten()
            .map(|e| {
                let v: serde_json::Value =
                    serde_json::from_str(&std::fs::read_to_string(e.path()).unwrap()).unwrap();
                v["net"].as_str().unwrap().to_owned()
            })
            .collect();
        nets.sort();
        nets.dedup();
        let pours_dir = d.path().join("boards/main/pours");
        std::fs::create_dir_all(&pours_dir).unwrap();
        let mut r = seed ^ 0x706f_7572;
        let write = |name: &str, mut v: serde_json::Value| {
            v["format"] = serde_json::json!(ryueda::conn::format_of("ryueda.pour", &v));
            v["kind"] = serde_json::json!("ryueda.pour");
            std::fs::write(
                pours_dir.join(format!("{name}.json")),
                ryueda::canonical::to_string(&v),
            )
            .unwrap();
        };
        for k in 0..5 {
            let net = &nets[(board_gen::next(&mut r) % nets.len() as u64) as usize];
            let (x, y) = (
                (board_gen::next(&mut r) % 30) as i64 * 1_000_000,
                (board_gen::next(&mut r) % 20) as i64 * 1_000_000,
            );
            let (w, h) = (6_000_000, 5_000_000);
            write(
                &format!("p{k}"),
                serde_json::json!({
                    "net": net,
                    "layer": if k % 2 == 0 { "top" } else { "bottom" },
                    "priority": (board_gen::next(&mut r) % 3) as i64,
                    "contour": {"start": [x, y], "edges": [
                        {"type": "line", "to": [x + w, y]}, {"type": "line", "to": [x + w, y + h]},
                        {"type": "line", "to": [x, y + h]}, {"type": "line", "to": [x, y]}]},
                }),
            );
        }
        write(
            "plane",
            serde_json::json!({"net": nets[0], "layer": "bottom", "whole": true}),
        );
        let p = ryueda::project::Project::load(d.path()).unwrap();
        let c = drc::check(&p, &p.boards[&id]).unwrap();
        let pours: Vec<_> = p.boards[&id]
            .pours
            .iter()
            .filter(|(_, l)| l.faults.is_empty())
            .filter_map(|(k, l)| Some((k.clone(), l.item.as_ref().ok()?.clone())))
            .collect();
        filled += pours.len();
        let order = fill_in_order(&pours, &c.shapes, &c.rules, &c.preset, &[]);
        for threads in [1, 8] {
            let got: Vec<PourInfo> = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| fill_all(&pours, &c.shapes, &c.rules, &c.preset, &[]));
            assert_eq!(got.len(), order.len(), "seed {seed}");
            for (g, w) in got.iter().zip(&order) {
                assert_eq!(
                    (
                        &g.id,
                        &g.polygons.polygons,
                        &g.regions,
                        &g.places,
                        &g.thermals
                    ),
                    (
                        &w.id,
                        &w.polygons.polygons,
                        &w.regions,
                        &w.places,
                        &w.thermals
                    ),
                    "seed {seed}, {threads} threads"
                );
                assert_eq!(
                    (g.islands_removed, &g.uncertain),
                    (w.islands_removed, &w.uncertain),
                    "seed {seed}, {threads} threads"
                );
                // The error bound may be tighter (a pour no longer inherits
                // a far pour's through a cut that met nothing): the owner's
                // call whether "equal but the bound" stands (review of
                // 8.B). `tiled` isn't compared: it holds the tiles' own
                // bounds and hashes, which only a later fill of the same
                // pour reads (tile reuse is always fill_all against
                // fill_all), never an answer, a file or a golden.
                assert!(g.polygons.bound <= w.polygons.bound);
            }
        }
    }
    println!("{filled} pours over 16 boards");
    assert!(filled > 0);
}

/// The buck's project in `dir/board`, BOOT and PH paired at 90 Ω (PH out
/// of `power`, whose 1 mm width would make the pair 1 mm wide), BOOT's
/// track deleted: by the CLI in process, no daemon.
fn buck_paired(dir: &std::path::Path) -> std::path::PathBuf {
    let board = dir.join("board");
    std::fs::create_dir_all(&board).unwrap();
    let run = |args: &[&str]| {
        let mut cmd = assert_cmd::Command::cargo_bin("ryueda").unwrap();
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(&board)
            .env("RYUEDA_NO_DAEMON", "1")
            .env("RYUEDA_ID_SEED", "props")
            .env("RYUEDA_CONFIG_DIR", dir.join("config"))
            .env("RYUEDA_CACHE_DIR", dir.join("cache"));
        let out = cmd.args(args).output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"], true, "{args:?}: {v}");
    };
    run(&["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run(&args);
    }
    run(&[
        "net",
        "edit",
        "buck/boot",
        "--pair-with",
        "ph",
        "--polarity",
        "p",
        "--impedance",
        "90 Ohm",
    ]);
    run(&[
        "net",
        "edit",
        "buck/ph",
        "--impedance",
        "90 Ohm",
        "--class",
        "",
    ]);
    run(&["board", "track", "delete", buck_board::BOARD, "bjp6knfuuh"]);
    board
}

/// Design 1036's legality for pairs and tunes (ryueda 8.C): on the buck
/// with BOOT and PH paired, 16 seeds of `board pair` (random waypoints
/// between C7 and U1, corners and mode) and `board tune` (one half by a
/// random length) either refuse or add no DRC error but the signal
/// findings they don't settle (routecmd's NOT_LEGALITY); a dry run
/// answers what its write then answers; Live equals a rebuild. The
/// generated boards have no pair (their nets are a chain), hence the buck.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test board_props"
)]
fn pairs_and_tunes_add_no_drc_error() {
    use serde_json::{Value, json};
    let mut rng = {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        }
    };
    let d = tempfile::tempdir().unwrap();
    let pristine = buck_paired(d.path());
    let bid = buck_board::BOARD;
    let id = ryueda::id::Id::parse(bid, "board").unwrap();
    let legality = [
        Code::NetOpen,
        Code::CopperDangling,
        Code::DrcLength,
        Code::DrcPairSkew,
        Code::DrcPairUncoupled,
        Code::DrcPairGap,
        Code::DrcImpedance,
        Code::DrcReferenceVoid,
    ];
    let (mut wrote, mut refused) = (0, 0);
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for seed in 0..16u64 {
        // Each seed on its own copy of the board as set up.
        let w = tempfile::tempdir().unwrap();
        let board = w.path().join("board");
        copy_tree(&pristine, &board);
        let mut s = ryueda::session::Session::open(&board).unwrap();
        let errors = |s: &mut ryueda::session::Session| -> std::collections::BTreeSet<String> {
            s.board_check(&id)
                .unwrap()
                .findings
                .iter()
                .filter(|f| f.is_error())
                .map(|f| f.id.clone())
                .collect()
        };
        // Waypoints below C7 (y 12.3 mm) and above U1's pins (10.9 mm).
        let mm = |v: u64| format!("{}", v as f64 / 1000.0);
        let x = 13_400 + rng() % 1_200;
        let y0 = 11_500 + rng() % 400;
        let y1 = 11_000 + rng() % 300;
        let steps = json!([{"through": [mm(x), mm(y0)]}, {"through": [mm(x), mm(y1)]}]);
        let corners = ["45", "arc"][(rng() % 2) as usize];
        let mode = ["shove", "walkaround", "strict"][(rng() % 3) as usize];
        let pair = json!({"net": "boot", "from": "C7", "to": "U1", "steps": steps,
                          "corners": corners, "radius": "1.2mm", "mode": mode, "id": format!("s{seed}")});
        let before = errors(&mut s);
        // The dry run first, then the write: the same answer but dry_run.
        s.begin_dry();
        let dry = ryueda::board::paircmd::pair(&mut s, bid, &pair, None);
        s.end_dry();
        let got = ryueda::board::paircmd::pair(&mut s, bid, &pair, None);
        match (&dry, &got) {
            (Ok(a), Ok(b)) => {
                let strip = |v: &Value| {
                    let mut v = v.clone();
                    for k in ["dry_run", "revision"] {
                        v.as_object_mut().unwrap().remove(k);
                    }
                    v
                };
                assert_eq!(strip(a), strip(b), "seed {seed}: dry run against write");
            }
            (Err(a), Err(b)) => assert_eq!(a.code, b.code, "seed {seed}"),
            _ => panic!("seed {seed}: dry {dry:?} against write {got:?}"),
        }
        let check = |s: &mut ryueda::session::Session, what: &str, ask: &Value| {
            let c = s.board_check(&id).unwrap();
            let added: Vec<_> = c
                .findings
                .iter()
                .filter(|f| f.is_error() && !before.contains(&f.id) && !legality.contains(&f.code))
                .collect();
            assert!(added.is_empty(), "seed {seed} {what} {ask}: {added:?}");
            let disk = ryueda::project::Project::load(&board).unwrap();
            let fresh = drc::check(&disk, &disk.boards[&id]).unwrap();
            assert_eq!(
                ryueda::board::live::said(&c),
                ryueda::board::live::said(&fresh),
                "seed {seed} {what}: kept vs rebuilt"
            );
        };
        match got {
            Ok(v) => {
                wrote += 1;
                *kinds.entry(format!("pair {mode}")).or_default() += 1;
                check(&mut s, "pair", &pair);
                // Tune BOOT's half by 0.2 to 2 mm.
                let t = v["tracks"][0]["id"].as_str().unwrap().to_owned();
                let now = ryueda::board::length::of_net(
                    &s.board_check(&id).unwrap().shapes,
                    &ryueda::board::preset::jlc_4l_stackup(),
                    "boot",
                )
                .length_nm
                .unwrap();
                let by = 200_000 + (rng() % 1_800_000) as i64;
                let side = ["left", "right", "both"][(rng() % 3) as usize];
                let tune = json!({"net": "boot", "track": t, "target": now + by, "side": side});
                match ryueda::board::tunecmd::tune(&mut s, bid, &tune, None) {
                    Ok(_) => {
                        wrote += 1;
                        *kinds.entry("tune".into()).or_default() += 1;
                        check(&mut s, "tune", &tune);
                    }
                    Err(e) => {
                        refused += 1;
                        *kinds.entry(format!("tune {:?}", e.code)).or_default() += 1;
                        assert!(
                            matches!(
                                e.code,
                                Code::TuneNoRoom
                                    | Code::TuneShort
                                    | Code::InvalidParam
                                    | Code::RouteBlocked
                            ),
                            "seed {seed} tune: {e:?}"
                        );
                    }
                }
            }
            Err(e) => {
                refused += 1;
                *kinds.entry(format!("pair {:?}", e.code)).or_default() += 1;
                assert!(
                    matches!(
                        e.code,
                        Code::RouteBlocked
                            | Code::RouteAmbiguous
                            | Code::RouteCrosses
                            | Code::RouteNoRoom
                            | Code::PairCrossed
                            | Code::InvalidParam
                    ),
                    "seed {seed} pair: {e:?}"
                );
            }
        }
    }
    println!("pairs and tunes: {wrote} written, {refused} refused: {kinds:?}");
    assert!(wrote >= 8, "{wrote} written, {refused} refused: {kinds:?}");
}

/// Bands of lanes add no DRC error (ryueda 24.B): on 16 seeded boards of
/// two to four layers with some tracks deleted, `board lanes` between the
/// opened connections, with both kinds of ends, in every mode, on top and
/// bottom, either refuses with one of the design's codes and leaves every
/// file as it was, or adds no error but what its open nets are, moves
/// nothing locked, and keeps the state a rebuild from disk has; its dry
/// run answers as it does.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test board_props"
)]
fn lanes_add_no_drc_error() {
    use serde_json::{Value, json};
    /// A net, its one open connection's two nearest points and their layers.
    type Open = (String, [i64; 2], [i64; 2], [usize; 2]);
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let mut boards = 0;
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    let mut wrote = [0usize; 2];
    for seed in 0..64u64 {
        if boards == 16 {
            break;
        }
        let spec = board_gen::seeded_multilayer(seed);
        if spec.layers > 4 {
            continue;
        }
        boards += 1;
        let mut x = seed + 1;
        let mut r = move |n: usize| (board_gen::next(&mut x) >> 8) as usize % n;
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        // Tracks a run of files apart, so their nets lie near each other.
        let tracks = d.path().join("boards/main/tracks");
        let mut names: Vec<_> = std::fs::read_dir(&tracks)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        names.sort();
        let first = r(names.len().saturating_sub(12).max(1));
        for gone in names.iter().skip(first).take(12) {
            std::fs::remove_file(gone).unwrap();
        }
        let mut s = ryueda::session::Session::open(d.path()).unwrap();
        for round in 0..8 {
            let free = round % 2 == 1;
            // Nets with one open connection, a run of them.
            let c = s.board_check(&id).unwrap();
            let open: Vec<Open> = c
                .conn
                .report
                .opens
                .iter()
                .filter_map(|o| {
                    let all = ryueda::board::connect::connections(&c.conn, o);
                    let [one] = all.as_slice() else { return None };
                    Some((
                        o.net.clone(),
                        [one.distance.a.x, one.distance.a.y],
                        [one.distance.b.x, one.distance.b.y],
                        [c.conn.layer_of(&one.a.0), c.conn.layer_of(&one.b.0)],
                    ))
                })
                .collect();
            if open.len() < 2 {
                break;
            }
            let n = 2 + r(5.min(open.len() - 1));
            let from = r(open.len() - n + 1);
            let some = &open[from..from + n];
            let mean = |f: &dyn Fn(&Open) -> i64| some.iter().map(f).sum::<i64>() / n as i64;
            let (a, b) = (
                [mean(&|o| o.1[0]), mean(&|o| o.1[1])],
                [mean(&|o| o.2[0]), mean(&|o| o.2[1])],
            );
            let mut near = |p: [i64; 2]| p.map(|v| v + r(3_000) as i64 * 1_000 - 1_500_000);
            let mut through = vec![near(a)];
            if round % 3 == 0 {
                through.push(near([(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]));
            }
            through.push(near(b));
            let mode = ["shove", "walkaround", "strict"][r(3)];
            let layer = ["top", "bottom"][r(2)];
            let corners = ["45", "90"][r(2)];
            let ask = json!({
                "nets": some.iter().map(|o| match round % 4 {
                    // The ends given as the points they are by default: a bare
                    // point is on the band's layer, so only where both are.
                    2 if o.3 == [if layer == "top" { 0 } else { spec.layers - 1 }; 2] => json!({"net": o.0, "from": o.1, "to": o.2}),
                    _ => json!({"net": o.0}),
                }).collect::<Vec<_>>(),
                "through": through,
                "ends": if free { "free" } else { "anchors" },
                "order": "given",
                "mode": mode,
                "layer": layer,
                "corners": corners,
                "id": format!("r{round}"),
            });
            let said = |s: &mut ryueda::session::Session| {
                ryueda::board::live::said(&s.board_check(&id).unwrap())
            };
            let before: std::collections::BTreeSet<String> = c
                .findings
                .iter()
                .filter(|f| f.is_error())
                .map(|f| f.id.clone())
                .collect();
            drop(c);
            let was = said(&mut s);
            let files = board_gen::files(d.path());
            s.begin_dry();
            let dry = ryueda::board::lanecmd::lanes(&mut s, "main", &ask, None);
            s.end_dry();
            assert_eq!(files, board_gen::files(d.path()), "seed {seed}: a dry run");
            assert_eq!(was, said(&mut s), "seed {seed} {ask}: after a dry run");
            let got = ryueda::board::lanecmd::lanes(&mut s, "main", &ask, None);
            let how = |v: &str| format!("{} {mode} {v}", if free { "free" } else { "ends" });
            match (dry, got) {
                (Ok(a), Ok(b)) => {
                    let strip = |mut v: Value| {
                        for k in ["dry_run", "revision"] {
                            v.as_object_mut().unwrap().remove(k);
                        }
                        v
                    };
                    let (a, b) = (strip(a), strip(b));
                    assert_eq!(a, b, "seed {seed} {ask}: dry run against write");
                    wrote[usize::from(free)] += 1;
                    let pushed = if b.get("shoved").is_some() {
                        "pushed"
                    } else {
                        "laid"
                    };
                    *kinds.entry(how(pushed)).or_default() += 1;
                    let c = s.board_check(&id).unwrap();
                    let added: Vec<_> = c
                        .findings
                        .iter()
                        .filter(|f| f.is_error() && !before.contains(&f.id))
                        .filter(|f| !matches!(f.code, Code::NetOpen | Code::CopperDangling))
                        .collect();
                    assert!(added.is_empty(), "seed {seed} {ask}: {added:?}");
                    // Each lane joins its net's one open connection.
                    if !free {
                        for (net, ..) in some {
                            let open = c.conn.report.opens.iter().any(|o| &o.net == net);
                            assert!(!open, "seed {seed} {ask}: {net} is still open");
                        }
                    }
                    let disk = ryueda::project::Project::load(d.path()).unwrap();
                    let fresh = drc::check(&disk, &disk.boards[&id]).unwrap();
                    assert_eq!(
                        ryueda::board::live::said(&c),
                        ryueda::board::live::said(&fresh),
                        "seed {seed} {ask}: kept vs rebuilt"
                    );
                    // Nothing locked moved.
                    let now = board_gen::files(d.path());
                    for (k, v) in &files {
                        if String::from_utf8_lossy(v).contains("\"locked\"") {
                            assert_eq!(now.get(k), Some(v), "seed {seed} {ask}: {k}");
                        }
                    }
                }
                (Err(a), Err(e)) => {
                    assert_eq!(a.code, e.code, "seed {seed} {ask}");
                    assert_eq!(files, board_gen::files(d.path()), "seed {seed} {ask}");
                    assert_eq!(was, said(&mut s), "seed {seed} {ask}: after {e:?}");
                    *kinds.entry(how(&format!("{:?}", e.code))).or_default() += 1;
                    assert!(
                        matches!(
                            e.code,
                            Code::RouteBlocked
                                | Code::RouteAmbiguous
                                | Code::RouteNoRoom
                                | Code::RouteCrosses
                                | Code::InvalidParam
                        ),
                        "seed {seed} {ask}: {e:?}"
                    );
                }
                (a, b) => panic!("seed {seed} {ask}: dry {a:?} against write {b:?}"),
            }
        }
    }
    println!("lanes: {boards} boards, {wrote:?} written with ends and free: {kinds:?}");
    assert_eq!(boards, 16);
    assert!(wrote[0] >= 4 && wrote[1] >= 4, "{wrote:?}: {kinds:?}");
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (a, b) = (e.path(), to.join(e.file_name()));
        if e.file_type().unwrap().is_dir() {
            copy_tree(&a, &b);
        } else {
            std::fs::copy(&a, &b).unwrap();
        }
    }
}

/// Rewires the buck by one seeded edit of its design (ryueda 16.H): a pin
/// left open, put on another net or rail; two of a part's pins swapped; two
/// like parts' wiring exchanged; a part made another of its kind; its value
/// or a parameter set. `files` holds the project's.
fn rewire(files: &mut std::collections::BTreeMap<String, Vec<u8>>, r: &mut u64) {
    use serde_json::{Value, json};
    let parts: Vec<String> = files
        .keys()
        .filter(|k| k.starts_with("blocks/buck/components/"))
        .cloned()
        .collect();
    let read = |f: &std::collections::BTreeMap<String, Vec<u8>>, k: &str| -> Value {
        serde_json::from_slice(&f[k]).unwrap()
    };
    let at = |n: usize, r: &mut u64| (board_gen::next(r) % n as u64) as usize;
    let path = parts[at(parts.len(), r)].clone();
    let mut v = read(files, &path);
    let pins: Vec<String> = v["pins"]
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    let kind = |v: &Value| v["of"]["id"].as_str().unwrap()[..2].to_owned();
    match board_gen::next(r) % 7 {
        0 | 1 if !pins.is_empty() => {
            v["pins"]
                .as_object_mut()
                .unwrap()
                .remove(&pins[at(pins.len(), r)]);
        }
        2 if !pins.is_empty() => {
            let nets: Vec<Value> = parts
                .iter()
                .filter_map(|p| Some(read(files, p)["pins"].as_object()?.clone()))
                .flat_map(|o| o.into_iter().map(|x| x.1))
                .collect();
            let net = nets[at(nets.len(), r)].clone();
            v["pins"][&pins[at(pins.len(), r)]] = net;
        }
        3 if pins.len() > 1 => {
            let (a, b) = (v["pins"][&pins[0]].clone(), v["pins"][&pins[1]].clone());
            v["pins"][&pins[0]] = b;
            v["pins"][&pins[1]] = a;
        }
        4 => {
            let like: Vec<&String> = parts
                .iter()
                .filter(|p| **p != path && kind(&read(files, p)) == kind(&v))
                .collect();
            if like.is_empty() {
                return;
            }
            let other = like[at(like.len(), r)].clone();
            let mut o = read(files, &other);
            let pins = v["pins"].clone();
            v["pins"] = o["pins"].clone();
            o["pins"] = pins;
            files.insert(other, ryueda::canonical::to_string(&o).into_bytes());
        }
        5 => {
            let like: Vec<String> = files
                .keys()
                .filter_map(|k| k.strip_prefix("library/components/")?.strip_suffix(".json"))
                .filter(|k| k[..2] == kind(&v))
                .map(str::to_owned)
                .collect();
            v["of"]["id"] = json!(like[at(like.len(), r)]);
        }
        _ => {
            if board_gen::next(r).is_multiple_of(2) {
                v["value"] = json!(format!("{}k", 1 + board_gen::next(r) % 90));
            } else {
                v["parameters"] = json!({"note": format!("n{}", board_gen::next(r) % 90)});
            }
        }
    }
    files.insert(path, ryueda::canonical::to_string(&v).into_bytes());
}

/// One seeded edit of the buck's board that moves what a kept lint rule
/// reads from afar (ryueda 16.H): a part or a via moved, a track gone, or a
/// pour's outline shifted, grown at a corner or deleted; or ryueda 25.B's
/// copper drawings and holes, added, moved or taken away.
fn rearrange(files: &mut std::collections::BTreeMap<String, Vec<u8>>, r: &mut u64) {
    use serde_json::{Value, json};
    const MM: i64 = 1_000_000;
    let of = |dir: &str| -> Vec<String> {
        let dir = format!("boards/{}/{dir}/", buck_board::BOARD);
        files
            .keys()
            .filter(|k| k.starts_with(&dir))
            .cloned()
            .collect()
    };
    let by = |r: &mut u64| (board_gen::next(r) % (4 * MM) as u64) as i64 - 2 * MM;
    let kind = board_gen::next(r) % 9;
    if kind > 6 {
        let at = (
            (board_gen::next(r) % (30 * MM) as u64) as i64,
            (board_gen::next(r) % (15 * MM) as u64) as i64,
        );
        let on = ["copper.top", "copper.in1", "copper.in2", "copper.bottom"];
        let layer = on[(board_gen::next(r) % 4) as usize];
        board_gen::unnetted(files, buck_board::BOARD, at, layer, r);
        return;
    }
    let from = of(match kind {
        0 | 1 => "placements",
        2 => "vias",
        3 => "tracks",
        _ => "pours",
    });
    if from.is_empty() {
        return;
    }
    let path = from[(board_gen::next(r) % from.len() as u64) as usize].clone();
    let mut v: Value = serde_json::from_slice(&files[&path]).unwrap();
    let (dx, dy) = (by(r), by(r));
    let shift = |p: &mut Value| {
        *p = json!([p[0].as_i64().unwrap() + dx, p[1].as_i64().unwrap() + dy]);
    };
    match kind {
        0..=2 => shift(&mut v["at"]),
        // A pour with no contour of its own is a plane: it stands.
        4 | 5 if v["contour"].is_object() => {
            shift(&mut v["contour"]["start"]);
            let edges = v["contour"]["edges"].as_array_mut().unwrap();
            let n = edges.len();
            for (i, e) in edges.iter_mut().enumerate() {
                // The whole outline, or its start alone, which ends it too.
                if kind == 4 || i + 1 == n {
                    shift(&mut e["to"]);
                }
            }
        }
        _ => {
            files.remove(&path);
            return;
        }
    }
    files.insert(path, ryueda::canonical::to_string(&v).into_bytes());
}

/// #2200's review: a live check's lint is a rebuild's after the design is
/// rewired, not only after the board is edited. What part serves which pin
/// (`picmd::served`) turns on the schematic's idioms, which an edit moves
/// with nothing about the parts a kept finding names; a net's farthest pad
/// or pour moves its PI mesh. The buck,
/// under thresholds low enough that most of its idioms are findings, its
/// design rewired, its board rearranged and either undone, in seeded turns.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded edit sequences")]
fn live_equals_a_rebuild_after_the_design_is_rewired() {
    use ryueda::board::live::{Live, said};
    use serde_json::json;
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures/buck-board");
    let id = ryueda::id::Id::parse(buck_board::BOARD, "board").unwrap();
    let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
    let mut stale = Vec::new();
    for seed in 0..8u64 {
        let d = tempfile::tempdir().unwrap();
        copy_tree(&fixture, d.path());
        let root = d.path().join("board");
        let mut files = board_gen::files(&root);
        files.insert(
            format!("boards/{}/lint.json", buck_board::BOARD),
            ryueda::canonical::to_string(&json!({
                "format": ryueda::board::lint::FORMAT,
                "kind": ryueda::board::lint::KIND,
                "params": {
                    "pcb_idiom_apart": {"reach_nm": 500_000, "crystal_reach_nm": 500_000},
                    "pcb_decap_far": {"loop_max_nm": 1_000_000},
                    "pcb_offaxis_entry": {"off_max_mdeg": 1_000},
                    "pcb_via_near_pad": {"gap_min_nm": 1_000_000},
                    "pcb_designator_far": {"reach_nm": 0},
                },
            }))
            .into_bytes(),
        );
        // No entry rule of the board's: DRC's own would judge the askew track,
        // and lint would leave it to that.
        files.insert(
            format!("boards/{}/rules.json", buck_board::BOARD),
            ryueda::canonical::to_string(&json!({
                "format": 1,
                "kind": "ryueda.board-rules",
                "defaults": {
                    "smd_entry": {"sides": "any", "corners": "allow", "angle": "any"},
                },
            }))
            .into_bytes(),
        );
        // A track that enters its pad askew.
        files.insert(
            format!("boards/{}/tracks/askew.json", buck_board::BOARD),
            ryueda::canonical::to_string(&json!({
                "format": 1, "kind": "ryueda.track", "layer": "top", "net": "ph",
                "points": [[14_775_000, 12_300_000], [16_500_000, 12_800_000]], "width_nm": 250_000,
            }))
            .into_bytes(),
        );
        // The project as its files are on disk, as a daemon reads them.
        let mut disk = board_gen::files(&root);
        let mut load = |f: &std::collections::BTreeMap<String, Vec<u8>>| {
            for (k, v) in f {
                if disk.get(k) != Some(v) {
                    std::fs::create_dir_all(root.join(k).parent().unwrap()).unwrap();
                    std::fs::write(root.join(k), v).unwrap();
                }
            }
            for k in disk.keys().filter(|k| !f.contains_key(*k)) {
                std::fs::remove_file(root.join(k)).unwrap();
            }
            disk = f.clone();
            ryueda::project::Project::load(&root).unwrap()
        };
        let p = load(&files);
        assert!(p.faults().iter().all(|f| !f.is_error()), "{:?}", p.faults());
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let mut history = vec![files.clone()];
        let mut r = seed ^ 0x7265_7769;
        for step in 0..40u32 {
            let what = match board_gen::next(&mut r) % 8 {
                0 | 1 if history.len() > 1 => {
                    history.pop();
                    files = history.last().unwrap().clone();
                    "undone"
                }
                2..=4 => {
                    rearrange(&mut files, &mut r);
                    history.push(files.clone());
                    "rearranged"
                }
                _ => {
                    rewire(&mut files, &mut r);
                    history.push(files.clone());
                    "rewired"
                }
            };
            let p = load(&files);
            let b = &p.boards[&id];
            live.update(&p, b).unwrap();
            let fresh = ryueda::board::drc::check(&p, b).unwrap();
            for f in &fresh.lint {
                *seen.entry(format!("{:?}", f.code)).or_default() += 1;
            }
            if said(live.check()) != said(&fresh) {
                // Each code whose findings differ, and those of each side.
                let of = |c: &drc::BoardCheck| -> std::collections::BTreeSet<String> {
                    c.lint
                        .iter()
                        .map(|f| &**f)
                        .chain(&c.findings)
                        .map(|f| serde_json::to_string(f).unwrap())
                        .collect()
                };
                let (a, b) = (of(live.check()), of(&fresh));
                stale.push(format!(
                    "seed {seed} step {step} {what}: kept only {:?}; rebuilt only {:?}",
                    a.difference(&b).collect::<Vec<_>>(),
                    b.difference(&a).collect::<Vec<_>>()
                ));
                break;
            }
        }
    }
    println!("lint codes after rewiring: {seen:?}");
    assert!(stale.is_empty(), "{}", stale.join("\n"));
    for code in [
        Code::PcbIdiomApart,
        Code::PcbDecapFar,
        Code::PcbOffaxisEntry,
    ] {
        assert!(
            seen.contains_key(&format!("{code:?}")),
            "no {code:?} after an edit: {seen:?}"
        );
    }
}

/// The three things a kept lint rule reads that no edit's scope holds
/// (`board::lint::read`), each moved with nothing dirty that a finding
/// names: which part serves which pin (the review's own case), and where a
/// net's PI mesh starts. The kept lint is a rebuild's after each, and each
/// does move a finding.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: whole checks of the buck")]
fn what_a_kept_lint_rule_reads_from_afar_is_judged_again() {
    use ryueda::board::live::{Live, said};
    use serde_json::{Value, json};
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures/buck-board");
    let id = ryueda::id::Id::parse(buck_board::BOARD, "board").unwrap();
    let on = |f: &str| format!("boards/{}/{f}.json", buck_board::BOARD);
    let square = |[x0, y0]: [i64; 2], side: i64| {
        let line = |x: i64, y: i64| json!({"type": "line", "to": [x, y]});
        let (x1, y1) = (x0 + side, y0 + side);
        json!({"start": [x0, y0], "edges": [line(x1, y0), line(x1, y1), line(x0, y1), line(x0, y0)]})
    };
    type Edit<'a> = &'a dyn Fn(&mut dyn FnMut(&str, &dyn Fn(&mut Value)));
    let cases: [(Code, Value, Value, Edit); 2] = [
        // R9's far pin opened: R7 and R8 serve other pins than they did.
        (
            Code::PcbIdiomApart,
            json!({"params": {"pcb_idiom_apart": {"reach_nm": 1_000_000}}}),
            json!({}),
            &|put| {
                put("blocks/buck/components/r9.json", &|v| {
                    v["pins"].as_object_mut().unwrap().remove("1");
                });
            },
        ),
        // A small pour of 5 V in the far corner, below every other, 30 um off
        // the mesh's cells. The copper marks its tiles (8 mm), which the
        // loops' windows stay clear of.
        (
            Code::PcbDecapFar,
            json!({"params": {"pcb_decap_far": {"loop_max_nm": 1_000_000}}}),
            json!({"defaults": {"pi": {"decoupling_loop_max_nm": 5_000_000}}}),
            &|put| {
                put(&on("pours/far"), &|v| {
                    *v = json!({"format": 1, "kind": "ryueda.pour", "layer": "top",
                        "net": "rail:v5v", "priority": 3, "islands": "keep",
                        "contour": square([30_430_000, 530_000], 1_000_000)});
                });
            },
        ),
    ];
    for (code, lint, rules, edit) in cases {
        let d = tempfile::tempdir().unwrap();
        copy_tree(&fixture, d.path());
        let root = d.path().join("board");
        let mut put = |path: &str, change: &dyn Fn(&mut Value)| {
            let at = root.join(path);
            let mut v = std::fs::read(&at)
                .map(|t| serde_json::from_slice(&t).unwrap())
                .unwrap_or_default();
            change(&mut v);
            std::fs::write(at, ryueda::canonical::to_string(&v)).unwrap();
        };
        let with = |v: &mut Value, more: &Value, kind: &str, format: u64| {
            *v = more.clone();
            v["kind"] = json!(kind);
            v["format"] = json!(format);
        };
        put(&on("lint"), &|v| {
            with(
                v,
                &lint,
                ryueda::board::lint::KIND,
                ryueda::board::lint::FORMAT,
            )
        });
        put(&on("rules"), &|v| with(v, &rules, "ryueda.board-rules", 1));
        let load = || {
            let p = ryueda::project::Project::load(&root).unwrap();
            assert!(p.faults().iter().all(|f| !f.is_error()), "{:?}", p.faults());
            p
        };
        let of = |c: &drc::BoardCheck| -> Vec<String> {
            c.lint
                .iter()
                .filter(|f| f.code == code)
                .map(|f| f.message.clone())
                .collect()
        };
        let p = load();
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let before = of(live.check());
        edit(&mut put);
        let p = load();
        let how = live.update(&p, &p.boards[&id]).unwrap();
        assert_ne!(how, ryueda::board::live::Update::Rebuilt, "{code:?}");
        let fresh = drc::check(&p, &p.boards[&id]).unwrap();
        println!("{code:?}: {before:#?} -> {:#?}", of(&fresh));
        assert_ne!(before, of(&fresh), "{code:?}: the edit moves nothing");
        assert_eq!(of(live.check()), of(&fresh), "{code:?}");
        assert_eq!(said(live.check()), said(&fresh), "{code:?}");
    }
}

/// `board::diff::objects` names exactly the object files an edit changed
/// (plan 14.B): seeded edits of generated boards, every kind of edit.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test board_props"
)]
fn diff_matches_the_objects_changed() {
    use std::collections::{BTreeMap, BTreeSet};
    for seed in 0..30u64 {
        let spec = board_gen::seeded(seed);
        let dir = tempfile::tempdir().unwrap();
        board_gen::write(dir.path(), &spec);
        let before = board_gen::files(dir.path());
        let mut after = before.clone();
        let mut r = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        board_gen::edit(&mut after, &spec, seed % 10, &mut r);
        let parsed = |m: &BTreeMap<String, Vec<u8>>, k: &str| {
            m.get(k)
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok())
        };
        let changed: BTreeSet<String> = before
            .keys()
            .chain(after.keys())
            .filter(|k| k.starts_with("boards/main/"))
            .filter(|k| !k.ends_with("/board.json") && !k.ends_with("/rules.json"))
            .filter(|k| parsed(&before, k) != parsed(&after, k))
            .cloned()
            .collect();
        let to_files = |m: &BTreeMap<String, Vec<u8>>| -> ryu_session::fresh::Files {
            m.iter()
                .map(|(k, v)| (k.clone(), v.clone().into()))
                .collect()
        };
        let objs =
            ryueda::board::diff::objects(&to_files(&before), &to_files(&after), "main", false);
        let named: BTreeSet<String> = objs.iter().map(|o| o.path.clone()).collect();
        assert_eq!(named, changed, "seed {seed}, edit kind {}", seed % 10);
        for o in &objs {
            let e = ryueda::board::diff::entry("main", o, &Default::default());
            assert!(e["ref"].as_str().unwrap().starts_with("main:"), "{e}");
        }
    }
}

/// ryueda 17.A on 16 seeded boards: `board unroute` of a part with
/// copper at its pads removes only tracks and vias and adds no error but
/// opens and dangling copper; `near` and `describe` answer the same on one
/// thread and eight.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded boards unrouted")]
fn unroutes_remove_only_copper_and_queries_are_deterministic() {
    let id = ryueda::id::Id::parse("main", "board").unwrap();
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let (one, eight) = (pool(1), pool(8));
    let (mut boards, mut unrouted) = (0, 0);
    for seed in 0..64u64 {
        if boards == 16 {
            break;
        }
        let spec = board_gen::seeded_multilayer(seed);
        if spec.layers > 4 {
            continue;
        }
        boards += 1;
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let mut s = ryueda::session::Session::open(d.path()).unwrap();
        let c = s.board_check(&id).unwrap();
        // Queries: the same on one thread and eight.
        let query = |c: &ryueda::board::drc::BoardCheck| {
            let mid = ryu_board::geom::Point::new(10_000_000, 10_000_000);
            let near = ryueda::board::near::within(
                &c.conn,
                &c.shapes,
                Some(&c.rules),
                &ryueda::board::near::From::Point(mid),
                5_000_000,
                &Default::default(),
            )
            .unwrap();
            let parts = ryueda::board::describe::parts(&c.conn, &c.shapes, &[]);
            let density = ryueda::board::describe::density(&c.conn, &c.shapes);
            (format!("{near:?}"), parts, density)
        };
        assert_eq!(
            one.install(|| query(&c)),
            eight.install(|| query(&c)),
            "seed {seed}"
        );
        // The first part with copper at its pads.
        let g = ryueda::board::unroute::Graph::of(&c.conn);
        let part = c.shapes.courtyards.iter().find(|ct| {
            !g.from_parts(std::slice::from_ref(&ct.occurrence), &Default::default())
                .is_empty()
        });
        let Some(part) = part else {
            continue;
        };
        let label = part.owner.rsplit(':').next().unwrap().to_owned();
        let before: std::collections::BTreeSet<String> = c
            .findings
            .iter()
            .filter(|f| f.is_error())
            .map(|f| f.id.clone())
            .collect();
        drop(c);
        let v = ryueda::board::unroute::unroute(
            &mut s,
            "main",
            std::slice::from_ref(&label),
            &[],
            None,
        )
        .unwrap_or_else(|e| panic!("seed {seed} {label}: {e:?}"));
        unrouted += 1;
        for r in v["removed"]["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .chain(v["removed"]["vias"].as_array().unwrap())
        {
            let r = r.as_str().unwrap();
            assert!(
                r.contains(":track/") || r.contains(":via/"),
                "seed {seed}: {r}"
            );
        }
        let c = s.board_check(&id).unwrap();
        let added: Vec<_> = c
            .findings
            .iter()
            .filter(|f| f.is_error() && !before.contains(&f.id))
            .filter(|f| !matches!(f.code, Code::NetOpen | Code::CopperDangling))
            .collect();
        assert!(added.is_empty(), "seed {seed} {label}: {added:?}");
    }
    println!("unroute properties: {boards} boards, {unrouted} parts unrouted");
    assert_eq!(boards, 16);
    assert!(unrouted >= 8, "{unrouted}");
}

/// `Project::with_writes` (ryueda 21.B, #1126) gives the project
/// `load_from` reads from the same files: the same items, faults,
/// revisions and boards, through seeded edits of generated boards and
/// their undos, a second board created and deleted, a file outside any
/// board's folder, and a manifest write (read whole).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: seeded edit sequences")]
fn with_writes_equals_load_from() {
    use std::collections::{BTreeMap, BTreeSet};
    let mut carried_steps = 0;
    let mut steps = 0;
    for seed in 0..8u64 {
        let spec = board_gen::seeded_multilayer(seed);
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let mut files = board_gen::files(d.path());
        let load = |f: &BTreeMap<String, Vec<u8>>| {
            ryueda::project::Project::load_from(
                d.path(),
                f,
                &Default::default(),
                &ryueda::pin::NoPins,
            )
            .unwrap()
        };
        let mut p = load(&files);
        let mut history = vec![files.clone()];
        let mut r = seed;
        for step in 0..16u32 {
            let mut next = files.clone();
            let mut written: BTreeSet<String> = BTreeSet::new();
            match board_gen::next(&mut r) % 15 {
                10 if history.len() > 1 => {
                    history.pop();
                    next = history.last().unwrap().clone();
                }
                11 => {
                    // A second board, main's files copied.
                    let copy: Vec<(String, Vec<u8>)> = next
                        .iter()
                        .filter(|(k, _)| k.starts_with("boards/main/"))
                        .map(|(k, v)| (k.replacen("boards/main/", "boards/second/", 1), v.clone()))
                        .collect();
                    next.extend(copy);
                }
                12 => next.retain(|k, _| !k.starts_with("boards/second/")),
                13 => {
                    // A file in `boards/` that is no board's, and one in a
                    // board's folder that is none of its kinds.
                    next.insert("boards/notes.txt".into(), b"x".to_vec());
                    next.insert("boards/main/tracks/Bad Name.json".into(), b"{}".to_vec());
                    // And a track naming a net its design lacks: its
                    // fault comes with it, carried as a load reads it.
                    let bad = |net: &str| {
                        format!(
                            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[2000000,1000000]],"width_nm":250000}}"#
                        )
                        .into_bytes()
                    };
                    let key = format!("boards/main/tracks/zz{step}.json");
                    next.insert(key.clone(), bad("no-such-net"));
                    let bad_net = carry(&p, &files, &next, &written);
                    assert_eq!(
                        format!("{bad_net:#?}"),
                        format!("{:#?}", load(&next)),
                        "seed {seed} step {step}: a bad net"
                    );
                    assert!(
                        bad_net
                            .board_faults
                            .iter()
                            .any(|f| f.error.code == ryueda::error::Code::BoardNetNotFound),
                        "seed {seed} step {step}"
                    );
                }
                14 => {
                    written.insert(ryueda::project::MANIFEST.to_owned());
                }
                k => {
                    board_gen::edit(&mut next, &spec, k.min(9), &mut r);
                    history.push(next.clone());
                }
            }
            let carried = carry(&p, &files, &next, &written);
            let fresh = load(&next);
            assert_eq!(
                format!("{carried:#?}"),
                format!("{fresh:#?}"),
                "seed {seed} step {step}: {written:?}"
            );
            steps += 1;
            if carried.shares_design(&p) {
                carried_steps += 1;
            }
            p = carried;
            files = next;
        }
    }
    // The property is of the carried path: most steps must take it.
    println!("carried {carried_steps} of {steps}");
    assert!(carried_steps * 2 > steps, "{carried_steps} of {steps}");
}

/// `p`, read from `before`, carried to `after` by
/// [`ryueda::project::Project::with_writes`]: the paths whose bytes
/// differ, and `also`, written.
fn carry(
    p: &ryueda::project::Project,
    before: &std::collections::BTreeMap<String, Vec<u8>>,
    after: &std::collections::BTreeMap<String, Vec<u8>>,
    also: &std::collections::BTreeSet<String>,
) -> ryueda::project::Project {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;
    let mut written: BTreeSet<&String> = also.iter().collect();
    written.extend(
        after
            .iter()
            .filter(|(k, v)| before.get(*k) != Some(*v))
            .map(|(k, _)| k),
    );
    written.extend(before.keys().filter(|k| !after.contains_key(*k)));
    let base: BTreeMap<String, Arc<[u8]>> = before
        .iter()
        .map(|(k, v)| (k.clone(), Arc::from(v.as_slice())))
        .collect();
    let over: BTreeMap<String, Option<Arc<[u8]>>> = written
        .iter()
        .map(|k| ((*k).clone(), after.get(*k).map(|v| Arc::from(v.as_slice()))))
        .collect();
    let src = ryueda::source::Overlay {
        base: &base,
        over: &over,
    };
    let paths: Vec<&str> = written.iter().map(|k| k.as_str()).collect();
    p.with_writes(&src, &paths, &Default::default(), &ryueda::pin::NoPins)
        .unwrap()
}

/// A file of the buck's board, as JSON without what every file starts with.
fn bare(files: &std::collections::BTreeMap<String, Vec<u8>>, k: &str) -> serde_json::Value {
    let mut v: serde_json::Value = serde_json::from_slice(&files[k]).unwrap();
    let o = v.as_object_mut().unwrap();
    o.remove("format");
    o.remove("kind");
    v
}

fn put(
    files: &mut std::collections::BTreeMap<String, Vec<u8>>,
    path: String,
    kind: &str,
    mut v: serde_json::Value,
) {
    v["format"] = serde_json::json!(ryueda::conn::format_of(kind, &v));
    v["kind"] = serde_json::json!(kind);
    files.insert(path, ryueda::canonical::to_string(&v).into_bytes());
}

/// Rules strict enough that the buck breaks most of what an edit keeps,
/// some of them scoped by a room or a pour (ryueda 27.A). No creepage:
/// every check judges it whole, so nothing of it is kept, and it takes most
/// of a second here.
fn strict_rules(r: &mut u64) -> serde_json::Value {
    use serde_json::json;
    const MM: i64 = 1_000_000;
    let settings = [
        ("clearance_nm", json!(400_000)),
        ("track_width_nm", json!(MM)),
        ("hole_clearance_nm", json!(MM)),
        ("edge_clearance_nm", json!(2 * MM)),
        (
            "clearance_by",
            json!({"track/track": MM, "smd_pad/track": MM, "track/via": MM}),
        ),
        (
            "same_net",
            json!({"smd_pad/smd_pad": 3 * MM, "smd_pad/via": MM, "via/via": MM}),
        ),
        ("via_in_pad", json!("forbidden")),
        ("mask", json!({"expansion_nm": 200_000})),
        ("mask", json!({"expansion_nm": -50_000})),
        ("paste", json!({"margin_nm": 50_000})),
        ("mask_sliver_min_nm", json!(MM)),
        ("silk_to_mask_nm", json!(MM)),
        ("connect", json!({"spokes": 2, "gap_nm": 300_000})),
        ("plane_clearance_nm", json!(400_000)),
        ("plane_neck_min_nm", json!(500_000)),
        ("via_mask", json!("tented")),
        ("vias_max", json!(1)),
        ("stub_max_nm", json!(1)),
        ("orientations", json!([0, 90_000])),
        ("sides", json!(["top"])),
        ("smd_to_plane_max_nm", json!(500_000)),
        ("silk_to_via_nm", json!(2 * MM)),
        ("silk_to_silk_nm", json!(2 * MM)),
        ("silk_to_edge_nm", json!(3 * MM)),
        (
            "silk_text",
            json!({"height_min_nm": 5 * MM, "stroke_min_nm": MM}),
        ),
        ("designator_orientation", json!("two")),
        ("return_path", json!("error")),
        ("return_stitch_max_nm", json!(MM)),
        ("acute_angle_min_mdeg", json!(100_000)),
        ("copper_sliver_min_nm", json!(MM / 2)),
        ("layer_pairs", json!([["top", "in1"]])),
        ("smd_to_corner_nm", json!(2 * MM)),
        ("smd_neck", json!({"width_max_ppm": 200_000})),
        (
            "smd_entry",
            json!({"sides": "ends", "corners": "forbid", "angle": "axis"}),
        ),
        (
            "smd_entry",
            json!({"sides": "any", "corners": "allow", "angle": "any"}),
        ),
        (
            "component_spacing",
            json!({"side_nm": 2 * MM, "end_nm": 2 * MM, "side_end_nm": 2 * MM}),
        ),
        ("under_parts", json!("forbid")),
        (
            "via_styles",
            json!([{"id": "a", "drill_nm": 900_000, "diameter_nm": 1_500_000}]),
        ),
        ("layers_allowed", json!(["bottom"])),
        ("corners", json!({"style": "90"})),
        ("via_stub_max_nm", json!(100_000)),
        ("testpoint_pads", json!({"kind": "via"})),
        ("testpoint", json!({"size_min_nm": 2 * MM})),
        ("impedance_tolerance_ppm", json!(1000)),
        (
            "neck",
            json!({"width_min_nm": 250_000, "length_max_nm": 2 * MM}),
        ),
    ];
    let scopes = [
        json!({"region": "a"}),
        json!({"touching": "a"}),
        json!({"in_pour": true}),
        json!({"not": {"region": "a"}}),
        json!({"not": {"in_pour": true}}),
        json!({"net": "*GND*"}),
        json!({"everything": true}),
    ];
    let mut v = json!({"defaults": {}, "scoped": {}, "classes": {"power": {
        "clearance_nm": 200_000, "track_width_nm": 1_000_000}}});
    for (k, x) in &settings {
        match board_gen::next(r) % 6 {
            0 => v["defaults"][*k] = x.clone(),
            n @ 1..=3 => {
                let scope = &scopes[(board_gen::next(r) % scopes.len() as u64) as usize];
                v["scoped"][format!("{}{n}", k.replace('_', "-"))] =
                    json!({"priority": n, "scope": scope, "set": {*k: x}});
            }
            _ => {}
        }
    }
    // Splits are judged where a return path is asked for and nothing near
    // stitches it.
    if board_gen::next(r).is_multiple_of(3) {
        v["defaults"]["return_path"] = json!("error");
        v["defaults"]["return_stitch_max_nm"] = json!(1_000);
    }
    v
}

/// What the buck's session property does in one step (ryueda 27.A).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Turn {
    /// Its copper or a part moved, or copper of no net.
    Board,
    /// A pin, a part or a value.
    Design,
    Room,
    Rules,
    /// A footprint's courtyard, silk or pads.
    Footprint,
    /// Tracks of a net that meet at a point, one more or one less.
    Joint,
    /// A pour's outline, reaching or leaving what is in it.
    Pour,
    /// A part turned or put on the other side.
    Turned,
    /// A part not fitted, a net renamed, put in another class or given an
    /// impedance.
    Named,
    /// A via's drill, ring or span.
    Via,
    Keepout,
    /// A track that enters a pad askew or takes the long way round.
    Track,
    /// The stackup's core, thicker or of a material nobody states.
    Stackup,
    Lint,
    /// The project's board lint or its organisation's, with a lock, and
    /// the codes either makes mandatory (ryueda 16.I).
    Layers,
    /// A board rule of the project's or its organisation's (ryueda 16.I).
    User,
    Undo,
    Redo,
    /// A request that writes nothing.
    Dry,
    /// The same request, writing.
    Written,
    /// A file gone, the board read without it, and put back.
    Missing,
}

/// A footprint without its courtyard.
fn uncourt(v: &mut serde_json::Value) {
    v["graphics"]
        .as_object_mut()
        .unwrap()
        .retain(|_, g| !g["layer"].as_str().unwrap_or("").starts_with("courtyard"));
}

/// One of eight tracks, four from each of two points.
fn fan(n: usize) -> serde_json::Value {
    const MM: i64 = 1_000_000;
    let from = [[26 * MM, 13 * MM], [6 * MM, 3 * MM]][n / 4];
    let (dx, dy) = [(4, 0), (4, 1), (3, 3), (0, 2)][n % 4];
    serde_json::json!({"layer": "bottom", "net": "comp", "width_nm": 200_000,
        "points": [from, [from[0] + dx * MM, from[1] + dy * MM / 2]]})
}

/// One step's edit of the files; the steps that aren't one do nothing. A
/// user's rule takes each of [`FORMS`] in turn, `forms` counting them.
fn turn(
    files: &mut std::collections::BTreeMap<String, Vec<u8>>,
    t: Turn,
    r: &mut u64,
    forms: &mut usize,
) {
    use serde_json::{Value, json};
    const MM: i64 = 1_000_000;
    let b = format!("boards/{}", buck_board::BOARD);
    let at = |n: usize, r: &mut u64| (board_gen::next(r) % n.max(1) as u64) as usize;
    let of = |files: &std::collections::BTreeMap<String, Vec<u8>>, dir: &str| -> Vec<String> {
        files
            .keys()
            .filter(|k| k.starts_with(dir))
            .cloned()
            .collect()
    };
    let rect = |(x0, y0): (i64, i64), (x1, y1): (i64, i64)| {
        let edges: Vec<Value> = [[x1, y0], [x1, y1], [x0, y1], [x0, y0]]
            .iter()
            .map(|to| json!({"type": "line", "to": to}))
            .collect();
        json!({"start": [x0, y0], "edges": edges})
    };
    let some = |r: &mut u64| {
        let (x, y) = (at(28, r) as i64 * MM, at(12, r) as i64 * MM);
        let (w, h) = (2 + at(14, r) as i64, 2 + at(8, r) as i64);
        ((x, y), (x + w * MM, y + h * MM))
    };
    match t {
        Turn::Board => rearrange(files, r),
        Turn::Design => rewire(files, r),
        Turn::Room => {
            let path = format!("{b}/rooms/{}.json", ["a", "a", "b"][at(3, r)]);
            if files.contains_key(&path) && at(4, r) == 0 {
                files.remove(&path);
                return;
            }
            let (p, q) = some(r);
            let of = ["C*", "R*", "none"][at(3, r)];
            let v = json!({"contour": rect(p, q), "strict": at(2, r) == 0,
                "parts": {"part": of}});
            put(files, path, ryueda::board::file::ROOM_KIND, v);
        }
        Turn::Rules => {
            let v = strict_rules(r);
            put(files, format!("{b}/rules.json"), "ryueda.board-rules", v);
        }
        Turn::Footprint => {
            let all = of(files, "library/footprints/");
            let which = at(6, r);
            // One footprint's paste, so that what forbids it goes again.
            let path = match which {
                2 => "library/footprints/r_0603.json".to_owned(),
                _ => all[at(all.len(), r)].clone(),
            };
            let mut v = bare(files, &path);
            match which {
                // No courtyard at all, then one that isn't closed.
                0 => uncourt(&mut v),
                1 => {
                    v["graphics"]["g1"] = json!({"layer": "courtyard.top", "type": "line",
                        "start": [-MM, MM], "end": [MM, -MM], "width_nm": 50_000});
                }
                2 => {
                    let mut pads = v["pads"].as_object().unwrap().values();
                    let use_ = match pads.any(|p| p["paste"] == "forbidden") {
                        true => "none",
                        false => "forbidden",
                    };
                    for pad in v["pads"].as_object_mut().unwrap().values_mut() {
                        pad["paste"] = json!(use_);
                    }
                }
                3 => {
                    let w = (1 + at(3, r) as i64) * MM;
                    v["graphics"]["g1"] = json!({"layer": "courtyard.top", "type": "rect",
                        "start": [-w, w], "end": [w, -w], "width_nm": 50_000});
                }
                4 => {
                    let w = (1 + at(3, r) as i64) * MM;
                    v["graphics"]["sk"] = json!({"layer": "silk.top", "type": "line",
                        "start": [-w, 0], "end": [w, 0], "width_nm": 150_000});
                }
                _ => {
                    for pad in v["pads"].as_object_mut().unwrap().values_mut() {
                        if let Some(x) = pad["size"][0].as_i64() {
                            pad["size"][0] =
                                json!((x + 100_000 * (at(3, r) as i64 - 1)).max(700_000));
                        }
                    }
                }
            }
            // The other library's of the same name, alike: either half of
            // the parts may be of it.
            let twin = format!("parts/{path}");
            if files.contains_key(&twin) {
                put(files, twin, "ryueda.footprint", v.clone());
            }
            put(files, path, "ryueda.footprint", v);
        }
        Turn::Joint => {
            // Up to four tracks from one of two points, so the one between
            // two others comes and goes.
            let n = at(8, r);
            let path = format!("{b}/tracks/fan{n}.json");
            if files.contains_key(&path) && at(2, r) == 0 {
                files.remove(&path);
                return;
            }
            put(files, path, "ryueda.track", fan(n));
        }
        Turn::Pour => {
            let path = format!(
                "{b}/pours/{}.json",
                ["extra", "half", "v3v3_top", "gnd_top"][at(4, r)]
            );
            if files.contains_key(&path) && at(4, r) == 0 {
                files.remove(&path);
                return;
            }
            let (p, q) = some(r);
            // `half` splits the ground plane the tracks on top return by.
            let (net, layer) = match path.rsplit('/').next().unwrap() {
                "extra.json" => ("rail:gnd", "bottom"),
                "half.json" => ("rail:v3v3", "in1"),
                "v3v3_top.json" => ("rail:v3v3", "top"),
                _ => ("rail:gnd", "top"),
            };
            let v = json!({"layer": layer, "net": net, "contour": rect(p, q), "priority": 1 + at(3, r)});
            let mut v = v;
            if layer == "in1" {
                // It joins no pad, and splits the plane all the same.
                v["islands"] = json!("keep");
            }
            put(files, path, "ryueda.pour", v);
        }
        Turn::Turned => {
            let all = of(files, &format!("{b}/placements/"));
            if all.is_empty() {
                return;
            }
            let path = all[at(all.len(), r)].clone();
            let mut v = bare(files, &path);
            if at(2, r) == 0 {
                v["rotation_mdeg"] = json!([90_000, 180_000, 270_000, 45_000][at(4, r)]);
            } else if v["side"] == "bottom" {
                v.as_object_mut().unwrap().remove("side");
            } else {
                v["side"] = json!("bottom");
            }
            put(files, path, "ryueda.placement", v);
        }
        Turn::Named => match at(5, r) {
            0 => {
                let all = of(files, "blocks/buck/components/");
                let path = all[at(all.len(), r)].clone();
                let mut v = bare(files, &path);
                v["dnp"] = json!(v["dnp"] != json!(true));
                put(files, path, "ryueda.component", v);
            }
            1 => {
                let all = of(files, "blocks/buck/nets/");
                let path = all[at(all.len(), r)].clone();
                let mut v = bare(files, &path);
                v["name"] = json!(format!("NET{}", at(40, r)));
                put(files, path, "ryueda.net", v);
            }
            2 | 3 => {
                let id = ["comp", "vsns", "buck_en", "boot"][at(4, r)];
                let path = format!("blocks/buck/nets/{id}.json");
                let mut v = bare(files, &path);
                v["impedance"] = json!(["50 Ohm", "5 Ohm", "400 Ohm", "80 Ohm"][at(4, r)]);
                put(files, path, "ryueda.net", v);
            }
            _ => {
                let mut all = of(files, "blocks/buck/nets/");
                all.extend(of(files, "rails/"));
                let path = all[at(all.len(), r)].clone();
                let kind = if path.starts_with("rails/") {
                    "ryueda.rail"
                } else {
                    "ryueda.net"
                };
                let mut v = bare(files, &path);
                if v.as_object_mut().unwrap().remove("class").is_none() {
                    v["class"] = json!("power");
                }
                put(files, path, kind, v);
            }
        },
        Turn::Via => {
            let all = of(files, &format!("{b}/vias/"));
            if all.is_empty() {
                return;
            }
            let path = all[at(all.len(), r)].clone();
            let mut v = bare(files, &path);
            let drill = [100_000, 200_000, 300_000][at(3, r)];
            v["drill_nm"] = json!(drill);
            v["diameter_nm"] = json!(drill + [50_000, 200_000, 400_000][at(3, r)]);
            if at(3, r) == 0 {
                v["from"] = json!("top");
                v["to"] = json!("in1");
            }
            put(files, path, "ryueda.via", v);
        }
        Turn::Keepout => {
            let path = format!("{b}/keepouts/k{}.json", at(2, r));
            if files.contains_key(&path) && at(3, r) == 0 {
                files.remove(&path);
                return;
            }
            let (p, q) = some(r);
            let keeps = [
                json!(["copper"]),
                json!(["vias", "holes"]),
                json!(["tracks", "pads"]),
                json!(["placements"]),
                json!(["pours"]),
            ];
            let layers = [json!(["all"]), json!(["top"])][at(2, r)].clone();
            let v = json!({"contour": rect(p, q), "layers": layers, "keeps": keeps[at(5, r)]});
            put(files, path, "ryueda.keepout", v);
        }
        Turn::Track => {
            let askew = at(3, r) == 0;
            let path = format!("{b}/tracks/{}.json", if askew { "askew" } else { "long" });
            if files.remove(&path).is_some() {
                return;
            }
            let v = if askew {
                json!({"layer": "top", "net": "ph", "width_nm": 250_000,
                    "points": [[14_775_000, 12_300_000], [16_500_000, 12_800_000]]})
            } else {
                // From C5's pad to C6's, the long way.
                let wide = [250_000, 14 * MM, 14 * MM][at(3, r)];
                let mut points = vec![[21_625_000, 7_300_000], [21_625_000, MM]];
                // In teeth, sometimes.
                if at(2, r) == 0 {
                    for k in 1..8 {
                        let y = MM + 400_000 * (k % 2);
                        let x = 21_625_000 - 160_000 * k;
                        points.extend([[x, points[points.len() - 1][1]], [x, y]]);
                    }
                }
                points.extend([
                    [20_175_000, points[points.len() - 1][1]],
                    [20_175_000, 7_300_000],
                ]);
                files.remove(&format!("{b}/tracks/5d5zfq2aya.json"));
                if wide > MM {
                    // Wider than any model of a line's impedance holds for.
                    let net = "blocks/buck/nets/comp.json".to_owned();
                    let mut v = bare(files, &net);
                    v["impedance"] = json!("50 Ohm");
                    put(files, net, "ryueda.net", v);
                    // Over 0.5 mm of dielectric with an εr: with none, no
                    // model asks, and one holds to 20 times its height.
                    let board = format!("{b}/board.json");
                    let mut v = bare(files, &board);
                    let st = ryueda::board::stackup::even(&ryueda::board::preset::JLC_2L, 4);
                    v["stackup"] = serde_json::to_value(st.unwrap()).unwrap();
                    for l in v["stackup"]["layers"].as_array_mut().unwrap() {
                        if l["kind"] == "dielectric" {
                            l["er_ppm"] = json!(4_400_000);
                        }
                    }
                    put(files, board, "ryueda.board", v);
                }
                json!({"layer": "top", "net": "comp",
                    "width_nm": wide,
                    "points": points})
            };
            put(files, path, "ryueda.track", v);
        }
        Turn::Stackup => {
            let path = format!("{b}/board.json");
            let mut v = bare(files, &path);
            if !v["stackup"].is_object() {
                let st = ryueda::board::stackup::even(&ryueda::board::preset::JLC_2L, 4);
                v["stackup"] = serde_json::to_value(st.unwrap()).unwrap();
            }
            let l = (v["stackup"]["layers"].as_array_mut().unwrap().iter_mut())
                .find(|l| l["kind"] == "dielectric")
                .unwrap();
            if at(2, r) == 0 {
                l["thickness_nm"] = json!(l["thickness_nm"].as_i64().unwrap() + 50_000);
            } else if l.as_object_mut().unwrap().remove("er_ppm").is_none() {
                l["er_ppm"] = json!(4_400_000);
            } else {
                // A material the presets don't know either.
                l["material"] = json!("something");
            }
            put(files, path, "ryueda.board", v);
        }
        Turn::Layers => {
            // What any board can answer, on one rule; another's threshold
            // everywhere.
            let scope = [
                json!({"part": "C*"}),
                json!({"not": {"part": "R*"}}),
                json!({"category": "capacitor"}),
                json!({"side": "top"}),
            ][at(4, r)]
            .clone();
            let far = |n: usize| json!(n as i64 * MM);
            let of = [
                ("pcb_designator_far", "reach_nm", far(at(3, r))),
                ("pcb_idiom_apart", "reach_nm", far(1 + at(4, r))),
                ("pcb_decap_far", "loop_max_nm", far(1 + at(9, r))),
            ];
            let n = at(3, r);
            let (all, some) = (&of[n], &of[(n + 1) % 3]);
            let mut set = json!({
                "params": {all.0: {all.1: all.2}},
                "weights": {"pcb_decap_far": 1 + at(5, r)},
                "scoped": {"near": {"priority": 1, "rule": some.0, "scope": scope,
                                    "params": {some.1: some.2}}},
            });
            let must = [
                "pcb_decap_far",
                "pcb_designator_far",
                "pcb_idiom_apart",
                "pcb_offaxis_entry",
            ];
            let n = at(2 * must.len(), r);
            if let Some(code) = must.get(n) {
                set["mandatory"] = json!([code]);
            }
            let (path, v) = if at(2, r) == 0 {
                (
                    "lint.json",
                    json!({"kind": "ryueda.lint", "format": 2, "board": set}),
                )
            } else {
                let mut v = json!({"kind": "ryueda.style", "format": 2, "lint": {"board": set}});
                if at(2, r) == 0 {
                    v["locks"] = json!([format!("lint.board.params.{}.{}", all.0, all.1)]);
                }
                ("org/style.json", v)
            };
            files.insert(
                path.to_owned(),
                ryueda::canonical::to_string(&v).into_bytes(),
            );
        }
        // What it requires is of the part and of others: near one, in a
        // room, off the edge, turned, on a layer; and of a net's copper.
        Turn::User => {
            let (id, dir) = [
                ("u1", "rules"),
                ("u2", "rules"),
                ("u3", "org/library/rules"),
                ("u4", "parts/library/rules"),
            ][at(4, r)];
            let path = format!("{dir}/{id}.json");
            if files.contains_key(&path) && at(4, r) == 0 {
                files.remove(&path);
                return;
            }
            let far = format!("{}mm", 1 + at(8, r));
            *forms += 1;
            let (select, require) = [
                (
                    json!({"all": [{"kind": "part"}, {"category": "capacitor"}]}),
                    json!({"distance": {"of": {"part": "U*"}, "max": far, "by": "edge"}}),
                ),
                (
                    json!({"all": [{"kind": "part"}, {"region": "a"}]}),
                    json!({"rotation": [90, 180]}),
                ),
                (json!({"kind": "part"}), json!({"board_edge": {"min": far}})),
                (
                    json!({"all": [{"kind": "track"}, {"not": {"in_pour": true}}]}),
                    json!({"on_layers": ["top"]}),
                ),
                (json!({"kind": "net"}), json!({"vias": {"max": at(4, r)}})),
                (
                    json!({"kind": "net"}),
                    json!({"corners": {"max": 1 + at(4, r)}}),
                ),
                (
                    json!({"kind": "net"}),
                    json!({"length_ratio": {"max": 1_000 + 200 * at(4, r)}}),
                ),
                (
                    json!({"kind": "silk"}),
                    json!({"text_height": {"min": far}}),
                ),
                // Measured to what moves, asked by where it is.
                (
                    json!({"kind": "part"}),
                    json!({"on_side": {"same_as": {"side": "top"}}}),
                ),
                (
                    json!({"kind": "part"}),
                    json!({"lined_up": {"with": {"region": "a"}, "axis": "x", "within": "0.1mm"}}),
                ),
                (
                    json!({"kind": "via"}),
                    json!({"distance": {"of": {"kind": "track"}, "min": far, "by": "edge"}}),
                ),
                (
                    json!({"kind": "track"}),
                    json!({"distance": {"of": {"kind": "smd_pad"}, "max": "1mm", "by": "centre"}}),
                ),
                (
                    json!({"kind": "part"}),
                    json!({"distance": {"of": {"kind": "pour"}, "max": "0.5mm", "by": "edge"}}),
                ),
            ][*forms % FORMS.len()]
            .clone();
            let mut v = json!({"id": id, "what": format!("A drawn {} rule", form(&require)), "select": select,
                "require": require, "weight": at(4, r)});
            if at(3, r) == 0 {
                v["mandatory"] = json!(true);
            }
            v["severity"] = json!(["warning", "error", "off"][at(3, r)]);
            v["format"] = json!(2);
            v["kind"] = json!("ryueda.rule");
            files.insert(path, ryueda::canonical::to_string(&v).into_bytes());
        }
        Turn::Lint => {
            let v = json!({"params": {
                "pcb_idiom_apart": {"reach_nm": (1 + at(4, r) as i64) * MM / 2, "crystal_reach_nm": MM / 2},
                "pcb_decap_far": {"loop_max_nm": (1 + at(4, r) as i64) * MM},
                "pcb_offaxis_entry": {"off_max_mdeg": 1_000 * (1 + at(5, r))},
                "pcb_via_near_pad": {"gap_min_nm": (1 + at(4, r) as i64) * MM / 4},
                "pcb_designator_far": {"reach_nm": at(3, r) as i64 * MM},
            }});
            let mut v = v;
            // Each now and then left to the layers under it.
            let codes: Vec<String> = (v["params"].as_object().unwrap().keys()).cloned().collect();
            for code in codes {
                if at(3, r) == 0 {
                    v["params"].as_object_mut().unwrap().remove(&code);
                }
            }
            // And by scope (ryueda 16.I): what a kept finding's threshold
            // is moves with its part's room and its copper's pour.
            let scopes = [
                json!({"region": "a"}),
                json!({"not": {"region": "a"}}),
                json!({"category": "capacitor"}),
                json!({"side": "top"}),
            ];
            let mut scoped = json!({});
            for (n, (rule, params)) in [
                (
                    "pcb_idiom_apart",
                    json!({"reach_nm": (1 + at(9, r) as i64) * MM}),
                ),
                (
                    "pcb_decap_far",
                    json!({"loop_max_nm": (1 + at(9, r) as i64) * MM}),
                ),
                (
                    "pcb_designator_far",
                    json!({"reach_nm": at(6, r) as i64 * MM}),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                if at(2, r) == 0 {
                    scoped[format!("s{n}")] = json!({"priority": n + 1, "rule": rule,
                        "scope": scopes[at(4, r)], "params": params});
                }
            }
            v["scoped"] = scoped;
            v["format"] = json!(ryueda::board::lint::FORMAT);
            v["kind"] = json!(ryueda::board::lint::KIND);
            files.insert(
                format!("{b}/lint.json"),
                ryueda::canonical::to_string(&v).into_bytes(),
            );
        }
        Turn::Undo | Turn::Redo | Turn::Dry | Turn::Written | Turn::Missing => {}
    }
}

/// A request that edits the buck: a part moved, a track or a via deleted.
fn asked(files: &std::collections::BTreeMap<String, Vec<u8>>, r: &mut u64) -> serde_json::Value {
    use serde_json::json;
    let b = buck_board::BOARD;
    let kind = ["placements", "tracks", "vias"][(board_gen::next(r) % 3) as usize];
    let dir = format!("boards/{b}/{kind}/");
    let ids: Vec<&str> = files
        .keys()
        .filter_map(|k| k.strip_prefix(&dir)?.strip_suffix(".json"))
        .collect();
    let id = ids
        .get((board_gen::next(r) % ids.len().max(1) as u64) as usize)
        .copied()
        .unwrap_or("none");
    match kind {
        "placements" => json!({"method": "board.place", "params": {"board": b,
            "ref": format!("supply:{id}"),
            "at": [format!("{}mm", 2 + board_gen::next(r) % 28), format!("{}mm", 2 + board_gen::next(r) % 12)]}}),
        "tracks" => json!({"method": "board.track.delete", "params": {"board": b, "tracks": [id]}}),
        _ => json!({"method": "board.via.delete", "params": {"board": b, "vias": [id]}}),
    }
}

/// A session kept through any sequence of steps says of its board what a
/// new session says, finding by finding (ryueda 27.A): the buck on disk
/// under strict rules, some scoped by room and by pour, its board, rooms,
/// rules, footprints and design edited, by hand and by request, undone and
/// redone, dry runs between, and files that go missing and come back. A
/// release run is [`COVERED`], and says what it never reached.
#[test]
fn a_session_says_what_a_fresh_one_says() {
    let (seeds, steps) = if let Ok(n) = std::env::var("RYUEDA_SEEDS") {
        (n.parse().unwrap(), 40)
    } else if cfg!(debug_assertions) {
        (2, 8)
    } else {
        COVERED
    };
    let first: u64 = std::env::var("RYUEDA_SEED").map_or(0, |s| s.parse().unwrap());
    // A thread a seed, each run on that one: seeds share nothing, and a
    // check spread over a shared pool waits on the others' work.
    let next = std::sync::atomic::AtomicU64::new(first);
    let ran = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(1, usize::from) {
            scope.spawn(|| {
                let one = rayon::ThreadPoolBuilder::new()
                    .num_threads(1)
                    .build()
                    .unwrap();
                loop {
                    let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if seed >= first + seeds {
                        return;
                    }
                    let got = one.install(|| session_run(seed, steps));
                    ran.lock().unwrap().push((seed, got));
                }
            });
        }
    });
    let mut ran = ran.into_inner().unwrap();
    ran.sort_by_key(|(seed, _)| *seed);
    let ran: Vec<Ran> = ran.into_iter().map(|(_, r)| r).collect();
    let stale: Vec<&str> = ran.iter().filter_map(|r| r.stale.as_deref()).collect();
    let mut turns: std::collections::BTreeMap<Turn, usize> = Default::default();
    let mut seen: std::collections::BTreeMap<String, [usize; 3]> = Default::default();
    for r in &ran {
        for (t, n) in &r.turns {
            *turns.entry(*t).or_default() += n;
        }
        for (c, n) in &r.seen {
            let s = seen.entry(c.clone()).or_default();
            (0..3).for_each(|i| s[i] += n[i]);
        }
    }
    println!("steps that changed the board's files or answer: {turns:?}");
    for (c, n) in &seen {
        println!("{c} came, went, stayed: {n:?}");
    }
    assert!(
        stale.is_empty(),
        "{} of {seeds}:\n{}",
        stale.len(),
        stale.join("\n")
    );
    if (seeds, steps) == COVERED && first == 0 {
        let missed = uncovered(&seen, &turns);
        assert!(missed.is_empty(), "not covered:\n{}", missed.join("\n"));
    }
}

/// The seeds, from the first, and the steps each that
/// [`a_session_says_what_a_fresh_one_says`] runs in release, and over which
/// [`uncovered`] must find nothing.
const COVERED: (u64, u32) = (32, 40);

/// What a run of the property never reached, a line each: a property that
/// never reaches a rule says nothing of it. A finding of every rule an edit
/// keeps comes, goes, and stands across a step that changed others; and
/// everything those rules read is changed, by the steps that move it.
fn uncovered(
    seen: &std::collections::BTreeMap<String, [usize; 3]>,
    turns: &std::collections::BTreeMap<Turn, usize>,
) -> Vec<String> {
    let mut out: Vec<String> = (reached().into_iter())
        .filter(|c| seen.get(c).is_none_or(|n| n.contains(&0)))
        .map(|c| format!("{c} came, went, stayed: {:?}", seen.get(&c)))
        .collect();
    let few = |t: &Turn| turns.get(t).copied().unwrap_or(0) < 5;
    // An input added to the table is added here.
    use Turn::*;
    let moves = |input: &str| -> &[Turn] {
        match input {
            "OwnCopper" => &[Board, Via, Track],
            "OwnArt" => &[Footprint, Turned],
            "Joints" => &[Joint],
            "Chain" => &[Board, Track, Joint],
            "Nearby" => &[Board, Keepout, Turned],
            "Pours" | "Islands" | "InPour" => &[Pour],
            "NetCopper" => &[Board, Track, Design],
            "Rooms" => &[Room],
            "Rules" => &[Rules, Lint, Layers, Stackup, Named],
            "Served" => &[Design],
            other => panic!("which steps change {other}?"),
        }
    };
    for input in drc::kept_reads() {
        for t in moves(&input).iter().filter(|t| few(t)) {
            out.push(format!("{input} by {t:?}: {:?} steps", turns.get(t)));
        }
    }
    for t in [Undo, Dry, Written, Missing, User]
        .iter()
        .filter(|t| few(t))
    {
        out.push(format!("{t:?}: {:?} steps", turns.get(t)));
    }
    out
}

/// What [`uncovered`] wants found: every kept rule's code, a user's board
/// rule and a mandatory one, and a finding judged by a value of each layer
/// (ryueda 16.I), `by <layer>` or `by <layer>:scoped`.
fn reached() -> Vec<String> {
    let sources = [
        "lint.json",
        "scoped",
        "project",
        "project:scoped",
        "org",
        "org:scoped",
    ];
    (drc::kept_codes().iter())
        .map(|c| format!("{c:?}"))
        .chain(["LintMandatory".to_owned()])
        .chain(sources.map(|s| format!("by {s}")))
        .chain(FORMS.map(|f| format!("a drawn {f} rule")))
        .chain(["org", "lib", "project"].map(|l| format!("a rule of {l}")))
        .collect()
}

/// What the property's user rules require (ryueda 16.I), as [`form`] names
/// each.
const FORMS: [&str; 13] = [
    "distance of part",
    "rotation",
    "board_edge",
    "on_layers",
    "vias",
    "corners",
    "length_ratio",
    "text_height",
    "on_side of top",
    "lined_up of a",
    "distance of track",
    "distance of smd_pad",
    "distance of pour",
];

/// What a drawn rule requires, and of what other thing.
fn form(require: &serde_json::Value) -> String {
    let (key, v) = require.as_object().unwrap().iter().next().unwrap();
    let of = ["of", "with", "same_as"].iter().find_map(|k| v.get(k));
    match of {
        Some(q) => {
            let mut q = (q.as_object().unwrap().iter()).map(|(k, v)| {
                if k == "part" {
                    "part"
                } else {
                    v.as_str().unwrap()
                }
            });
            format!("{key} of {}", q.next_back().unwrap())
        }
        None => key.clone(),
    }
}

/// The layers a finding's thresholds came from, as [`reached`] names them.
fn sources(f: &drc::Finding) -> std::collections::BTreeSet<String> {
    let of = |v: &serde_json::Value| {
        let s = v["source"].as_str()?;
        let layer = s.split_once("scoped:").map_or(s, |(l, _)| match l {
            "project:" => "project:scoped",
            "org:" => "org:scoped",
            _ => "scoped",
        });
        Some(format!("by {layer}"))
    };
    (f.details["params"].as_object().into_iter())
        .flat_map(|p| p.values().filter_map(of))
        .filter(|s| s != "by default")
        .chain(
            (f.code == ryueda::error::Code::LintRule)
                .then(|| f.message.split_once(": "))
                .flatten()
                .map(|(what, _)| what.to_lowercase()),
        )
        .chain(
            (f.code == ryueda::error::Code::LintRule)
                .then(|| format!("a rule of {}", f.details["layer"].as_str().unwrap_or(""))),
        )
        .collect()
}

/// [`uncovered`] names a kept code that never came, or never went, and a
/// step that was seldom made; and nothing when all are there.
#[test]
fn a_rule_the_property_never_reached_is_named() {
    let codes = reached();
    assert!(codes.len() > 8);
    let seen: std::collections::BTreeMap<String, [usize; 3]> =
        codes.iter().map(|c| (c.clone(), [1, 1, 1])).collect();
    use Turn::*;
    let turns: std::collections::BTreeMap<Turn, usize> = [
        Board, Via, Track, Footprint, Turned, Joint, Keepout, Pour, Design, Room, Rules, Lint,
        Stackup, Named, Undo, Dry, Written, Missing, Layers, User,
    ]
    .into_iter()
    .map(|t| (t, 5))
    .collect();
    assert_eq!(uncovered(&seen, &turns), Vec::<String>::new());
    for c in &codes {
        let mut none = seen.clone();
        none.remove(c);
        let mut stays = seen.clone();
        stays.insert(c.clone(), [1, 0, 1]);
        for part in [none, stays] {
            let got = uncovered(&part, &turns);
            assert_eq!(got.len(), 1, "{got:?}");
            assert!(got[0].starts_with(&format!("{c} came")), "{got:?}");
        }
    }
    for t in turns.keys() {
        let mut few = turns.clone();
        few.insert(*t, 4);
        let got = uncovered(&seen, &few);
        assert!(!got.is_empty(), "{t:?}");
        assert!(got.iter().all(|l| l.contains(&format!("{t:?}"))), "{got:?}");
    }
}

/// What a seed's run did.
#[derive(Default)]
struct Ran {
    /// Where the kept session first differed from a new one.
    stale: Option<String>,
    /// The steps that did something.
    turns: std::collections::BTreeMap<Turn, usize>,
    /// How often findings of each code came, went, and stayed across a
    /// step that changed another finding.
    seen: std::collections::BTreeMap<String, [usize; 3]>,
}

fn session_run(seed: u64, steps: u32) -> Ran {
    use ryueda::board::live::said;
    use ryueda::session::Session;
    use std::collections::{BTreeMap, BTreeSet};
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures/buck-board");
    let id = ryueda::id::Id::parse(buck_board::BOARD, "board").unwrap();
    let d = tempfile::tempdir().unwrap();
    copy_tree(&fixture, d.path());
    let root = d.path().join("board");
    let sync = |old: &BTreeMap<String, Vec<u8>>, new: &BTreeMap<String, Vec<u8>>| {
        for rel in old.keys().filter(|k| !new.contains_key(*k)) {
            std::fs::remove_file(root.join(rel)).unwrap();
        }
        for (rel, bytes) in new.iter().filter(|(k, v)| old.get(*k) != Some(*v)) {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
    };
    // What a session says of the board, or the error it can't be checked
    // for; and its findings by ID.
    type Told = (String, BTreeMap<String, String>);
    let told = |s: &mut Session| -> Told {
        if !s.project().boards.contains_key(&id) {
            return ("no board".to_owned(), Default::default());
        }
        match s.board_check(&id) {
            Ok(c) => {
                let all = c.findings.iter().chain(c.lint.iter().map(|f| &**f));
                // And its lint summed, which a session keeps from write to
                // write (ryueda 16.K).
                let prefs = ryueda::board::lint::prefs(s.project(), &s.project().boards[&id]);
                let sums = ryueda::board::lint::Sums::of(&c, &prefs);
                let priced = serde_json::to_string(&sums.findings()).unwrap();
                (
                    format!("{} {:?} {priced}", said(&c), sums.score),
                    all.flat_map(|f| {
                        let by = sources(f).into_iter().map(|s| (format!("{} {s}", f.id), s));
                        by.chain([(f.id.clone(), format!("{:?}", f.code))])
                    })
                    .collect(),
                )
            }
            Err(e) => (format!("{:?}: {}", e.code, e.message), Default::default()),
        }
    };
    let mut r = seed ^ 0x7365_7373;
    // Each seed starts at another form.
    let mut forms = seed as usize;
    let mut files = board_gen::files(&root);
    let was = files.clone();
    turn(&mut files, Turn::Rules, &mut r, &mut forms);
    turn(&mut files, Turn::Room, &mut r, &mut forms);
    turn(&mut files, Turn::Lint, &mut r, &mut forms);
    // An organisation (ryueda 16.I): a library of the project's own, in
    // its folder so that its files are edited as the rest are.
    let mut m: serde_json::Value = serde_json::from_slice(&files["ryueda.json"]).unwrap();
    m["libraries"]["org"] = serde_json::json!({"path": "org"});
    m["libraries"]["parts"] = serde_json::json!({"path": "parts"});
    m["schematic"] = serde_json::json!({"style_from": "org"});
    files.insert(
        "ryueda.json".into(),
        ryueda::canonical::to_string(&m).into_bytes(),
    );
    let org = serde_json::json!({"default_unit": "mm", "format": 1, "kind": "ryueda.project",
        "project": "74e9231df4f6068d7bf2ad26a17a5994", "project_kind": "library"});
    files.insert(
        "org/ryueda.json".into(),
        ryueda::canonical::to_string(&org).into_bytes(),
    );
    // Another library, which half the parts are of: its rules judge those
    // alone.
    let parts: Vec<(String, Vec<u8>)> = (files.iter())
        .filter(|(k, _)| k.starts_with("library/"))
        .map(|(k, v)| (format!("parts/{k}"), v.clone()))
        .collect();
    files.extend(parts);
    let lib = serde_json::json!({"default_unit": "mm", "format": 1, "kind": "ryueda.project",
        "project": "74e9231df4f6068d7bf2ad26a17a5995", "project_kind": "library"});
    files.insert(
        "parts/ryueda.json".into(),
        ryueda::canonical::to_string(&lib).into_bytes(),
    );
    let of = files
        .iter_mut()
        .filter(|(k, _)| k.starts_with("blocks/buck/components/"));
    for (_, v) in of.step_by(2) {
        let mut c: serde_json::Value = serde_json::from_slice(v).unwrap();
        assert!(c["of"].is_object(), "{c}");
        c["of"]["library"] = serde_json::json!("parts");
        *v = ryueda::canonical::to_string(&c).into_bytes();
    }
    turn(&mut files, Turn::Layers, &mut r, &mut forms);
    for _ in 0..4 {
        turn(&mut files, Turn::User, &mut r, &mut forms);
    }
    // Every track of the fans, so that one between two others can go at
    // once (#2183): built a step at a time, three seldom met.
    for n in 0..8 {
        let path = format!("boards/{}/tracks/fan{n}.json", buck_board::BOARD);
        put(&mut files, path, "ryueda.track", fan(n));
    }
    // And some footprints with no courtyard, whose parts' silk is still
    // theirs (#1913).
    let all: Vec<String> = (files.keys())
        .filter(|k| k.starts_with("library/footprints/"))
        .cloned()
        .collect();
    for path in all {
        if board_gen::next(&mut r).is_multiple_of(2) {
            let mut v = bare(&files, &path);
            uncourt(&mut v);
            put(&mut files, path, "ryueda.footprint", v);
        }
    }
    sync(&was, &files);
    let mut kept = Session::open(&root).unwrap();
    let mut ran = Ran::default();
    let (_, mut before) = told(&mut kept);
    let (mut undo, mut redo) = (Vec::new(), Vec::new());
    let mut log = Vec::new();
    for step in 0..steps {
        use Turn::*;
        const TURNS: [Turn; 42] = [
            Board, Board, Board, Board, Design, Design, Room, Room, Rules, Rules, Footprint,
            Footprint, Joint, Joint, Joint, Pour, Pour, Pour, Turned, Turned, Named, Named, Named,
            Lint, Undo, Undo, Redo, Dry, Dry, Written, Missing, Via, Via, Keepout, Track, Stackup,
            Layers, Layers, User, User, Track, Track,
        ];
        let t = TURNS[(board_gen::next(&mut r) % 42) as usize];
        log.push(t);
        let old = files.clone();
        let ask = |s: &mut Session, r: &mut u64, dry: bool| {
            let mut call = asked(&old, r);
            call["params"]["dry_run"] = serde_json::json!(dry);
            call["params"]["allow_errors"] = serde_json::json!(true);
            let method = call["method"].as_str().unwrap();
            let call = ryueda::proto::Call::from_rpc(method, Some(call["params"].clone())).unwrap();
            ryueda::server::answer(s, None, None, call, &Default::default())
        };
        let mut did = false;
        match t {
            Undo => {
                if let Some(f) = undo.pop() {
                    redo.push(std::mem::replace(&mut files, f));
                }
            }
            Redo => {
                if let Some(f) = redo.pop() {
                    undo.push(std::mem::replace(&mut files, f));
                }
            }
            Dry => {
                did = ask(&mut kept, &mut r, true).is_ok();
                assert_eq!(board_gen::files(&root), files, "a dry run wrote");
            }
            Written => {
                did = ask(&mut kept, &mut r, false).is_ok();
                files = board_gen::files(&root);
                if files != old {
                    undo.push(old.clone());
                    redo.clear();
                }
            }
            Missing => {
                let all: Vec<&String> = (files.keys())
                    .filter(|k| k.ends_with(".json") && k.contains('/'))
                    .collect();
                let gone = all[(board_gen::next(&mut r) % all.len() as u64) as usize].clone();
                let mut without = files.clone();
                without.remove(&gone);
                sync(&files, &without);
                kept.refresh_changes().unwrap();
                let (a, b) = (told(&mut kept), told(&mut Session::open(&root).unwrap()));
                sync(&without, &files);
                did = true;
                if a.0 != b.0 {
                    ran.stale = Some(differ(seed, step, &log, &a.0, &b.0) + ", without " + &gone);
                    return ran;
                }
            }
            _ => {
                // Three rules at a step: there are many forms to reach.
                for _ in 0..if t == Turn::User { 3 } else { 1 } {
                    turn(&mut files, t, &mut r, &mut forms);
                }
                if files != old {
                    undo.push(old.clone());
                    redo.clear();
                }
            }
        }
        if t != Written {
            sync(&old, &files);
        }
        kept.refresh_changes().unwrap();
        let (a, now) = told(&mut kept);
        let (b, _) = told(&mut Session::open(&root).unwrap());
        if a != b {
            let mut moved: Vec<&String> = (old.iter())
                .filter(|(k, v)| files.get(*k) != Some(*v))
                .map(|(k, _)| k)
                .collect();
            moved.extend(files.keys().filter(|k| !old.contains_key(*k)));
            ran.stale = Some(format!(
                "{}\n  after {moved:?}",
                differ(seed, step, &log, &a, &b)
            ));
            if let Ok(keep) = std::env::var("RYUEDA_KEEP") {
                for (side, f) in [("before", &old), ("after", &files)] {
                    for (rel, bytes) in f {
                        let path = std::path::Path::new(&keep).join(format!("{seed}/{side}/{rel}"));
                        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                        std::fs::write(path, bytes).unwrap();
                    }
                }
            }
            return ran;
        }
        if did || files != old {
            *ran.turns.entry(t).or_default() += 1;
        }
        let of =
            |m: &BTreeMap<String, String>| -> BTreeSet<String> { m.values().cloned().collect() };
        let moved = now.keys().ne(before.keys());
        for c in of(&now).union(&of(&before)).cloned() {
            let ids = |m: &BTreeMap<String, String>| -> BTreeSet<String> {
                (m.iter().filter(|(_, x)| **x == c).map(|(i, _)| i.clone())).collect()
            };
            let (x, y) = (ids(&before), ids(&now));
            let n = ran.seen.entry(c).or_default();
            n[0] += usize::from(y.difference(&x).next().is_some());
            n[1] += usize::from(x.difference(&y).next().is_some());
            n[2] += usize::from(moved && x.intersection(&y).next().is_some());
        }
        before = now;
    }
    ran
}

/// The first line two answers differ at, by finding where they are findings.
fn differ(seed: u64, step: u32, log: &[Turn], kept: &str, fresh: &str) -> String {
    let (a, b) = kept
        .split('\n')
        .zip(fresh.split('\n'))
        .find(|(a, b)| a != b)
        .unwrap_or((kept, fresh));
    let of = |t: &str| -> Vec<String> {
        serde_json::from_str::<Vec<serde_json::Value>>(t)
            .map(|v| v.iter().map(|f| f.to_string()).collect())
            .unwrap_or_else(|_| vec![t.chars().take(600).collect()])
    };
    let (a, b) = (of(a), of(b));
    let only = |x: &[String], y: &[String]| -> Vec<String> {
        x.iter()
            .filter(|f| !y.contains(f))
            .take(3)
            .cloned()
            .collect()
    };
    format!(
        "seed {seed} step {step} {log:?}:\n  kept only {:#?}\n  fresh only {:#?}",
        only(&a, &b),
        only(&b, &a)
    )
}
