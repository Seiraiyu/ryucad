//! What the writer writes reads back as written.

use ryu_ipc2581::doc::testing::{sw, two_layer};
use ryu_ipc2581::read;

#[test]
fn a_board_reads_back_feature_for_feature() {
    let b = two_layer();
    let t = ryu_ipc2581::write(&b, &sw()).unwrap();
    let got = read::read(&t).unwrap();
    assert_eq!(got.layers, ["top", "bottom", "d1"]);
    assert_eq!(
        got.components,
        [(
            "R1".to_owned(),
            "r0402".to_owned(),
            [1_000_000, 1_000_000],
            90_000,
            false
        )]
    );
    assert_eq!(got.nets["gnd"], [("R1".to_owned(), "1".to_owned())]);
    let top = &got.features["top"];
    assert_eq!(top.len(), 1);
    assert_eq!(top[0].0.as_deref(), Some("gnd"));
    // The pad's contour, corner for corner, in nanometres: its start and
    // four steps back to it.
    assert_eq!(
        top[0].1,
        [vec![
            [700_000, 700_000],
            [1_300_000, 700_000],
            [1_300_000, 1_300_000],
            [700_000, 1_300_000],
            [700_000, 700_000]
        ]]
    );
    assert_eq!(
        got.holes["drill.pth"],
        [([5_000_000, 5_000_000], 300_000, "VIA".to_owned())]
    );
}

#[test]
fn a_bottom_part_is_written_as_readers_place_it() {
    // ryueda turns a bottom part's mirrored footprint by r (Place: R(r)
    // after the mirror); IPC-2581's readers mirror after turning (Allegro
    // and KiCad 10 place their own pins so, #1422), so the file says -r.
    let mut b = two_layer();
    b.components[0].bottom = true;
    for (r, want) in [
        (12_345, 347_655),
        (90_000, 270_000),
        (180_000, 180_000),
        (0, 0),
    ] {
        b.components[0].rotation_mdeg = r;
        let got = read::read(&ryu_ipc2581::write(&b, &sw()).unwrap()).unwrap();
        assert_eq!(
            (got.components[0].3, got.components[0].4),
            (want, true),
            "{r}"
        );
    }
    // A top part's turn is as given.
    b.components[0].bottom = false;
    b.components[0].rotation_mdeg = 90_000;
    let got = read::read(&ryu_ipc2581::write(&b, &sw()).unwrap()).unwrap();
    assert_eq!((got.components[0].3, got.components[0].4), (90_000, false));
}

/// Every board the writer writes parses back through the general reader
/// (ryueda 11.E): the test board turned, moved and sided many ways, its
/// components, nets and copper as written.
#[test]
fn every_written_board_parses_back() {
    let mut seed = 7u64;
    let mut next = |m: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % m
    };
    for _ in 0..20 {
        let mut b = two_layer();
        let c = &mut b.components[0];
        c.bottom = next(2) == 0;
        c.rotation_mdeg = (next(360) * 1_000 + next(1_000)) as i64;
        let text = ryu_ipc2581::write(&b, &sw()).unwrap();
        let d = ryu_ipc2581::parse::parse(&text).unwrap();
        assert_eq!(d.step.components.len(), b.components.len());
        for c in &b.components {
            let p = d
                .step
                .components
                .iter()
                .find(|x| x.refdes == c.refdes)
                .unwrap();
            assert_eq!(p.at, [c.at.x, c.at.y]);
            assert_eq!(p.xform.mirror, c.bottom);
            let turn = if c.bottom {
                (360_000 - c.rotation_mdeg.rem_euclid(360_000)).rem_euclid(360_000)
            } else {
                c.rotation_mdeg
            };
            assert_eq!(p.xform.rotation_mdeg, turn);
        }
        let pins: usize = d.step.nets.values().map(Vec::len).sum();
        assert_eq!(
            pins,
            read::read(&text)
                .unwrap()
                .nets
                .values()
                .map(Vec::len)
                .sum::<usize>()
        );
        assert!(d.step.features.iter().map(|f| f.sets.len()).sum::<usize>() > 0);
    }
}

/// Seeded boards (ryueda 11.E, Task 9) written and parsed back, compared
/// with the `Board` written, not with another reader: each component's
/// place, side and turn; each net's pins; per layer, every item's net,
/// pin and contour points (corners and arcs' centres, rectangles and arcs
/// alike); every drill hole's place, diameter and plating.
#[test]
fn seeded_boards_parse_back_as_written() {
    use ryu_board::geom::{Arc, Contour, Dir, Edge, Point, Region};
    use ryu_board::model::Polarity;
    use ryu_board::shape::Shape;
    use ryu_ipc2581::doc::testing::rect_region;
    use ryu_ipc2581::parse::geom::{Drawn, Path, Step};
    use ryu_ipc2581::{Hole, Item, Usage};
    use std::collections::{BTreeMap, BTreeSet};

    let mut seed = 11u64;
    let mut next = |m: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % m
    };
    // A region's points: each edge's start, and each arc's centre.
    let region_points = |r: &Region| -> BTreeSet<[i64; 2]> {
        let mut out = BTreeSet::new();
        for e in r.outer.edges() {
            let s = e.start();
            out.insert([s.x, s.y]);
            if let Edge::Arc(a) = e {
                out.insert([a.centre.x, a.centre.y]);
            }
        }
        out
    };
    let path_points = |p: &Path, out: &mut BTreeSet<[i64; 2]>| {
        out.insert(p.start);
        for s in &p.steps {
            out.insert(s.to());
            if let Step::Arc { center, .. } = s {
                out.insert(*center);
            }
        }
    };
    for round in 0..12 {
        let mut b = two_layer();
        // Parts on both sides at seeded turns, each with a pad on its side.
        b.components.clear();
        b.layers[0].items.clear();
        b.layers[1].items.clear();
        let mut want: BTreeMap<
            (String, Option<String>, Option<(String, String)>),
            Vec<BTreeSet<[i64; 2]>>,
        > = BTreeMap::new();
        for k in 0..(2 + next(5) as usize) {
            let refdes = format!("R{}", k + 1);
            let bottom = next(2) == 0;
            let at = Point::new(
                1_000_000 + 1_000_000 * k as i64,
                2_000_000 + next(5) as i64 * 500_000,
            );
            let net = format!("n{}", next(3));
            b.components.push(ryu_ipc2581::Component {
                refdes: refdes.clone(),
                package: "r0402".into(),
                part: "10k".into(),
                at,
                rotation_mdeg: (next(360) * 1_000) as i64,
                bottom,
                through: false,
                populate: true,
                nets: vec![("1".into(), net.clone())],
            });
            let pad = rect_region(at, 400_000 + 100_000 * next(4) as i64, 600_000);
            let layer = usize::from(bottom);
            want.entry((
                b.layers[layer].name.clone(),
                Some(net.clone()),
                Some((refdes.clone(), "1".into())),
            ))
            .or_default()
            .push(region_points(&pad));
            b.layers[layer].items.push(Item {
                shape: Shape::regions(Polarity::Positive, [pad]),
                usage: Usage::Termination,
                net: Some(net),
                pin: Some((refdes, "1".into())),
            });
        }
        // A copper area with an arc edge: a half disc on the top.
        let c = Point::new(6_000_000, 6_000_000);
        let r = 500_000 + 100_000 * next(5) as i64;
        let (a, e) = (Point::new(c.x - r, c.y), Point::new(c.x + r, c.y));
        let half = Region::solid(
            Contour::new(vec![
                Edge::line(a, e),
                Edge::Arc(Arc {
                    start: e,
                    end: a,
                    centre: c,
                    dir: Dir::Ccw,
                }),
            ])
            .unwrap(),
        );
        want.entry(("top".into(), Some("n0".into()), None))
            .or_default()
            .push(region_points(&half));
        b.layers[0].items.push(Item {
            shape: Shape::regions(Polarity::Positive, [half]),
            usage: Usage::None,
            net: Some("n0".into()),
            pin: None,
        });
        // Holes: plated and not, at seeded places.
        b.drills[0].holes = (0..3)
            .map(|i| Hole {
                at: Point::new(2_000_000 + 2_000_000 * i, 8_000_000),
                to: None,
                diameter: 300_000 + 100_000 * next(4) as i64,
                plated: next(2) == 0,
                via: false,
            })
            .collect();
        b.bom[0].refdes = b.components.iter().map(|c| c.refdes.clone()).collect();

        let text = ryu_ipc2581::write(&b, &sw()).unwrap();
        let d = ryu_ipc2581::parse::parse(&text).unwrap();
        // Components.
        for c in &b.components {
            let p = d
                .step
                .components
                .iter()
                .find(|x| x.refdes == c.refdes)
                .unwrap();
            assert_eq!(
                (p.at, p.xform.mirror),
                ([c.at.x, c.at.y], c.bottom),
                "round {round}"
            );
            let turn = if c.bottom {
                (360_000 - c.rotation_mdeg.rem_euclid(360_000)).rem_euclid(360_000)
            } else {
                c.rotation_mdeg
            };
            assert_eq!(p.xform.rotation_mdeg, turn, "round {round} {}", c.refdes);
            for (pin, net) in &c.nets {
                assert!(
                    d.step.nets[net].contains(&(c.refdes.clone(), pin.clone())),
                    "round {round}: {}.{pin} on {net}",
                    c.refdes
                );
            }
        }
        // Copper: every item as written.
        let mut got: BTreeMap<
            (String, Option<String>, Option<(String, String)>),
            Vec<BTreeSet<[i64; 2]>>,
        > = BTreeMap::new();
        for f in d
            .step
            .features
            .iter()
            .filter(|f| f.layer == "top" || f.layer == "bottom")
        {
            for s in &f.sets {
                let mut areas = |pin: Option<(String, String)>, drawn: &[Drawn]| {
                    for x in drawn {
                        if let Drawn::Area { contour, .. } = x {
                            let mut pts = BTreeSet::new();
                            path_points(&contour.outer, &mut pts);
                            got.entry((f.layer.clone(), s.net.clone(), pin.clone()))
                                .or_default()
                                .push(pts);
                        }
                    }
                };
                areas(None, &s.features);
                for p in &s.pads {
                    areas(p.pin.clone(), &p.features);
                }
            }
        }
        for v in want.values_mut().chain(got.values_mut()) {
            v.sort();
        }
        assert_eq!(got, want, "round {round}");
        // Holes.
        let holes: BTreeSet<([i64; 2], i64, bool)> = d
            .step
            .features
            .iter()
            .flat_map(|f| &f.sets)
            .flat_map(|s| &s.holes)
            .map(|h| (h.at, h.diameter, h.plating != "NONPLATED"))
            .collect();
        let written: BTreeSet<([i64; 2], i64, bool)> = b.drills[0]
            .holes
            .iter()
            .map(|h| ([h.at.x, h.at.y], h.diameter, h.plated))
            .collect();
        assert_eq!(holes, written, "round {round}");
    }
}
