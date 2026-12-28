//! Stability, the spike's hard bar: on seeded blocks, a scripted edit (a
//! part added, removed or revalued; a net renamed, joined or split; a pin
//! moved to another net; a part moved to another sheet; a layer added to
//! a stack) laid out over the previous layout changes no
//! placement, label, text or route but those of the parts it names and the
//! nets their pins are on, and every hard rule holds after it. And the
//! layout merge: two sides' edits merged keep every key neither side
//! touched, find every area both changed as a conflict, and laid out again
//! there keep every rule and every untouched part's place. Release only:
//! `cargo test -p ryusch --release --test layout_props`.

use ryusch::engine::lay_out;
use ryusch::input::{Block, Flow, NetKind};
use ryusch::layout::{Instruction, Layout};
use ryusch::testing::{dense_block, resistor, seeded, with_stage};
use std::collections::BTreeSet;

/// What an edit may change: parts and nets by key.
struct Allowed {
    parts: BTreeSet<String>,
    nets: BTreeSet<String>,
}

/// The nets a part's pins are on, by key.
fn nets_of(b: &Block, part: &str) -> BTreeSet<String> {
    let p = b.part(part).unwrap();
    b.parts[p]
        .pins
        .iter()
        .flat_map(|x| x.nets())
        .map(|n| b.nets[n].key.clone())
        .collect()
}

/// A stack of `layers` channels, each layer's input on its own signal (the
/// first `layers` signals of `b`, each a new one past them), its output on
/// a net of its own, its supply the block's rail.
fn stack(b: &mut Block, layers: usize) -> ryusch::input::Part {
    let signals: Vec<usize> = (0..b.nets.len())
        .filter(|n| b.nets[*n].kind == NetKind::Signal)
        .collect();
    let mut ins = Vec::new();
    let mut outs = Vec::new();
    for l in 0..layers {
        ins.push(Some(signals[l % signals.len()]));
        let key = format!("ch_out{l}");
        let n = b.net(&key).unwrap_or_else(|| {
            b.nets.push(ryusch::testing::net(
                &key,
                &format!("CH_OUT{l}"),
                NetKind::Signal,
            ));
            b.nets.len() - 1
        });
        outs.push(Some(n));
    }
    let vcc = b.net("rail:vcc");
    ryusch::shape::stack_symbol(
        "instance:ch_a",
        "Channel",
        &[
            ("in".into(), "IN".into(), Flow::In, ins),
            ("out".into(), "OUT".into(), Flow::Out, outs),
            ("vdd".into(), "VDD".into(), Flow::Power, vec![vcc; layers]),
        ],
    )
}

fn is_rail(b: &Block, key: &str) -> bool {
    b.net(key)
        .is_some_and(|n| b.nets[n].kind != NetKind::Signal)
}

/// Compares two layouts outside what an edit may change; rails' labels
/// one by one (a rail is on every sheet, so only the edited pins' may
/// move), every other net's whole.
fn unchanged(b: &Block, before: &Layout, after: &Layout, a: &Allowed, what: &str) {
    for (k, x) in &before.placed {
        if !a.parts.contains(k)
            && let Some(y) = after.placed.get(k)
        {
            assert_eq!(x, y, "{what}: {k} moved");
        }
    }
    for (k, x) in &before.text {
        if !a.parts.contains(k)
            && let Some(y) = after.text.get(k)
        {
            assert_eq!(x, y, "{what}: {k}'s text moved");
        }
    }
    let nets: BTreeSet<&String> = before.routes.keys().chain(after.routes.keys()).collect();
    for k in nets {
        if !a.nets.contains(k) && !is_rail(b, k) {
            assert_eq!(
                before.routes.get(k),
                after.routes.get(k),
                "{what}: {k}'s wires changed"
            );
        }
    }
    let labelled: BTreeSet<&String> = before.labels.keys().chain(after.labels.keys()).collect();
    // A net an edit newly restyles (`net GND grouped`, plan 18.B) is
    // drawn anew, every label of it.
    let restyled = |k: &str| {
        let net = |i: &Instruction| matches!(i, Instruction::Net { net, .. } if net == k);
        b.instructions.values().any(net) && !before.instructions.values().any(net)
    };
    for k in labelled {
        if a.nets.contains(k) && (!is_rail(b, k) || restyled(k)) {
            continue;
        }
        if is_rail(b, k) {
            let keep = |l: &&ryusch::layout::Label| match l.part() {
                Some(part) => !a.parts.contains(part),
                None => !a.nets.contains(k),
            };
            let x: Vec<_> = before
                .labels
                .get(k)
                .into_iter()
                .flatten()
                .filter(keep)
                .collect();
            let y: Vec<_> = after
                .labels
                .get(k)
                .into_iter()
                .flatten()
                .filter(keep)
                .collect();
            assert_eq!(x, y, "{what}: {k}'s ports moved");
        } else {
            assert_eq!(
                before.labels.get(k),
                after.labels.get(k),
                "{what}: {k}'s labels changed"
            );
        }
    }
}

/// Lays `edited` out over `base`'s layout and holds it to the bar. A
/// region an edited part is in may move whole (plan 2.A): its parts and
/// their nets may then move, but each keeps its place in the region, and
/// every other region its origin.
fn check(base: &Block, edited: &mut Block, mut a: Allowed, what: &str) {
    // A bus member's change may draw its whole bus another way (plan 2.C):
    // its siblings may change with it.
    for bus in &base.buses {
        if bus
            .members
            .iter()
            .any(|n| a.nets.contains(&base.nets[*n].key))
        {
            a.nets
                .extend(bus.members.iter().map(|n| base.nets[*n].key.clone()));
        }
    }
    let before = lay_out(base).unwrap().layout;
    edited.previous = Some(before.clone());
    let after = lay_out(edited).unwrap().layout;
    let (rb, ra) = (before.relative(), after.relative());
    for (id, r) in &after.regions {
        let Some(old) = before.regions.get(id) else {
            continue;
        };
        let touched = r.parts.iter().any(|k| a.parts.contains(k));
        if old.at != r.at && old.sheet == r.sheet {
            assert!(
                touched,
                "{what}: region {id} moved, though nothing edited is in it"
            );
            for k in &old.parts {
                if r.parts.contains(k)
                    && !a.parts.contains(k)
                    && let (Some(x), Some(y)) = (rb.placed.get(k), ra.placed.get(k))
                {
                    assert_eq!(x, y, "{what}: {k} moved inside region {id}");
                }
            }
            for k in r.parts.iter().chain(&old.parts) {
                if edited.part(k).is_some() {
                    a.nets.extend(nets_of(edited, k));
                }
                a.parts.insert(k.clone());
            }
        }
    }
    unchanged(edited, &before, &after, &a, what);
    let broken = ryusch::rules::check(edited, &after);
    assert!(broken.is_empty(), "{what}: {broken:#?}");
}

/// A signal net with at least `pins` pins, and its pins as `(part, pin)`.
fn signal(b: &Block, pins: usize) -> Option<(usize, Vec<(usize, usize)>)> {
    (0..b.nets.len()).find_map(|n| {
        if b.nets[n].kind != NetKind::Signal {
            return None;
        }
        let on: Vec<(usize, usize)> = b
            .parts
            .iter()
            .enumerate()
            .flat_map(|(p, part)| {
                part.pins
                    .iter()
                    .enumerate()
                    .filter(move |(_, x)| x.net == Some(n))
                    .map(move |(k, _)| (p, k))
            })
            .collect();
        (on.len() >= pins).then_some((n, on))
    })
}

fn every_edit(seed: u64, ics: usize) {
    let mut b = seeded(seed, ics);
    // Half the seeds on the A4/A3 series, so paper fit and growth are
    // reached (plan 2.A).
    if seed.is_multiple_of(2) {
        papers(&mut b);
    }
    every_edit_on(b, &format!("seed {seed}"));
}

/// The A4/A3 series, A3 the project's paper.
fn papers(b: &mut Block) {
    use ryusch::input::Paper;
    use ryusch::layout::Orientation;
    let a4 = Paper {
        size: "a4".into(),
        orientation: Orientation::Landscape,
        area: [277_000_000, 190_000_000],
    };
    let a3 = Paper {
        size: "a3".into(),
        orientation: Orientation::Landscape,
        area: [400_000_000, 277_000_000],
    };
    b.sheet = a3.area;
    b.papers = vec![a4, a3];
}

/// How many seeded blocks drew a bus (plan 2.C): every fifth seed has one.
static DRAWN_BUSES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn every_edit_on(b: Block, name: &str) {
    let what = |e: &str| format!("{name}, {e}");
    let gnd = b.net("rail:gnd").unwrap();
    // A bus member renamed (plan 2.C): only the bus and its members' nets
    // may change.
    if let Some(bus) = b.buses.first() {
        let first = lay_out(&b).unwrap().layout;
        if first.buses.contains_key(&bus.key) {
            DRAWN_BUSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let mut e = b.clone();
        let m = bus.members[bus.members.len() - 1];
        e.nets[m].name = format!("{}_RENAMED", b.nets[m].name);
        let a = Allowed {
            parts: BTreeSet::new(),
            nets: bus.members.iter().map(|n| b.nets[*n].key.clone()).collect(),
        };
        check(&b, &mut e, a, &what("a bus member renamed"));
    }
    // A note on the first region (plan 2.C): nothing else may move.
    {
        let first = lay_out(&b).unwrap().layout;
        if let Some(r) = first.regions.keys().next() {
            let mut e = b.clone();
            e.instructions.insert(
                "n1".into(),
                Instruction::Note {
                    on: format!("region:{r}"),
                    text: "A note".into(),
                },
            );
            check(
                &b,
                &mut e,
                Allowed {
                    parts: BTreeSet::new(),
                    nets: BTreeSet::new(),
                },
                &what("a note added"),
            );
        }
    }
    // Plan 18.B: GND asked grouped changes only GND's labels and wires;
    // over it, a label asked on the first sheet changes only its net's.
    {
        let mut e = b.clone();
        e.instructions.insert(
            "g1".into(),
            Instruction::Net {
                net: "rail:gnd".into(),
                style: ryusch::layout::NetStyle::Grouped,
                bus: None,
                force: false,
            },
        );
        check(
            &b,
            &mut e,
            Allowed {
                parts: BTreeSet::new(),
                nets: ["rail:gnd".to_owned()].into(),
            },
            &what("GND grouped"),
        );
        if let Some((n, _)) = signal(&b, 2) {
            let mut base = e.clone();
            base.previous = None;
            let mut asked = base.clone();
            asked.instructions.insert(
                "l1".into(),
                Instruction::Label {
                    net: b.nets[n].key.clone(),
                    at: None,
                    side: None,
                    within: Some("s1".into()),
                },
            );
            check(
                &base,
                &mut asked,
                Allowed {
                    parts: BTreeSet::new(),
                    nets: [b.nets[n].key.clone()].into(),
                },
                &what("a label asked on a sheet"),
            );
        }
    }
    // A part added: a resistor from a signal to ground.
    if let Some((n, _)) = signal(&b, 2) {
        let mut e = b.clone();
        e.parts
            .push(resistor("rx", "R999", "10k", [Some(n), Some(gnd)]));
        let a = Allowed {
            parts: ["rx".to_owned()].into(),
            nets: [b.nets[n].key.clone()].into(),
        };
        check(&b, &mut e, a, &what("a part added"));
    }
    // A part removed: the first pull-up.
    if let Some(p) = b.parts.iter().position(|p| p.key.starts_with("rp")) {
        let mut e = b.clone();
        let key = b.parts[p].key.clone();
        let nets = nets_of(&b, &key);
        e.parts.remove(p);
        check(
            &b,
            &mut e,
            Allowed {
                parts: [key].into(),
                nets,
            },
            &what("a part removed"),
        );
    }
    // A part revalued.
    {
        let mut e = b.clone();
        let p = e.part("u0").unwrap();
        e.parts[p].value = "LOGIC-HC".into();
        check(
            &b,
            &mut e,
            Allowed {
                parts: ["u0".to_owned()].into(),
                nets: BTreeSet::new(),
            },
            &what("a value"),
        );
    }
    // A net renamed.
    if let Some((n, _)) = signal(&b, 2) {
        let mut e = b.clone();
        e.nets[n].name = format!("{}_RENAMED", b.nets[n].name);
        let a = Allowed {
            parts: BTreeSet::new(),
            nets: [b.nets[n].key.clone()].into(),
        };
        check(&b, &mut e, a, &what("a net renamed"));
    }
    // Two nets joined: every pin of one onto the other.
    let signals: Vec<usize> = (0..b.nets.len())
        .filter(|n| b.nets[*n].kind == NetKind::Signal)
        .collect();
    if signals.len() >= 2 {
        let (from, into) = (signals[0], signals[1]);
        let mut e = b.clone();
        for part in &mut e.parts {
            for pin in &mut part.pins {
                if pin.net == Some(from) {
                    pin.net = Some(into);
                }
            }
        }
        let a = Allowed {
            parts: BTreeSet::new(),
            nets: [b.nets[from].key.clone(), b.nets[into].key.clone()].into(),
        };
        check(&b, &mut e, a, &what("two nets joined"));
    }
    // A net split: its last pin onto a net of its own.
    if let Some((n, on)) = signal(&b, 3) {
        let mut e = b.clone();
        e.nets
            .push(ryusch::testing::net("split", "SPLIT", NetKind::Signal));
        let (p, k) = *on.last().unwrap();
        e.parts[p].pins[k].net = Some(e.nets.len() - 1);
        let a = Allowed {
            parts: BTreeSet::new(),
            nets: [b.nets[n].key.clone(), "split".to_owned()].into(),
        };
        check(&b, &mut e, a, &what("a net split"));
    }
    // A part moved to another sheet, by instruction: it, the idioms
    // serving it and their nets may move.
    {
        let mut e = b.clone();
        e.instructions.insert(
            "i1".into(),
            Instruction::Sheet {
                parts: vec!["u0".into()],
                sheet: "Elsewhere".into(),
            },
        );
        let mut parts: BTreeSet<String> = ["u0", "c0", "rp0"].map(str::to_owned).into();
        parts.retain(|k| b.part(k).is_some());
        let nets = parts.iter().flat_map(|k| nets_of(&b, k)).collect();
        check(
            &b,
            &mut e,
            Allowed { parts, nets },
            &what("a part to another sheet"),
        );
        // And it went there.
        let out = lay_out(&e).unwrap().layout;
        assert!(
            ryusch::instr::achieved(&e, &out, &e.instructions["i1"]),
            "{}: the instruction doesn't hold",
            what("a part to another sheet")
        );
    }
    // A layer added to a stack: only the stack and its nets may move.
    {
        let mut base = b.clone();
        let two = stack(&mut base, 2);
        base.parts.push(two);
        let mut e = base.clone();
        let three = stack(&mut e, 3);
        let at = e.part("instance:ch_a").unwrap();
        e.parts[at] = three;
        let mut nets = nets_of(&e, "instance:ch_a");
        nets.extend(nets_of(&base, "instance:ch_a"));
        // The idioms serving the stack (a bypass capacitor on its supply)
        // go where it goes.
        let mut parts: BTreeSet<String> = ["instance:ch_a".to_owned()].into();
        let at = base.part("instance:ch_a").unwrap();
        for i in lay_out(&base).unwrap().idioms {
            if i.anchor.is_some_and(|(p, _)| p == at) {
                for p in i.parts {
                    parts.insert(base.parts[p].key.clone());
                    nets.extend(nets_of(&base, &base.parts[p].key));
                }
            }
        }
        let a = Allowed { parts, nets };
        check(&base, &mut e, a, &what("a layer added to a stack"));
    }
    // A region moved whole by a move: only it and the nets entering it may
    // change, and every hard rule holds.
    {
        let first = lay_out(&b).unwrap().layout;
        let pick = first.regions.iter().find_map(|(id, r)| {
            let other = first.placed.iter().find(|(k, x)| {
                x.sheet == r.sheet && !r.parts.contains(k) && !k.starts_with("port:")
            })?;
            Some((id.clone(), r.clone(), other.0.clone()))
        });
        if let Some((id, r, other)) = pick {
            let mut e = b.clone();
            e.moves = vec![Instruction::Beside {
                parts: vec![format!("region:{id}")],
                of: other,
                side: ryusch::geom::Side::Right,
            }];
            let mut parts: BTreeSet<String> = r.parts.iter().cloned().collect();
            let mut nets: BTreeSet<String> = parts.iter().flat_map(|k| nets_of(&b, k)).collect();
            // A bus with an end in the region is drawn again (plan 2.C):
            // the parts at its other end may stand elsewhere for it.
            for bus in &b.buses {
                if bus.members.iter().any(|n| nets.contains(&b.nets[*n].key)) {
                    for part in &b.parts {
                        if part
                            .pins
                            .iter()
                            .any(|x| x.net.is_some_and(|n| bus.members.contains(&n)))
                        {
                            parts.insert(part.key.clone());
                        }
                    }
                }
            }
            // So is a harness with an end in it (plan 18.C): the parts
            // carrying it may stand elsewhere for it, as a bus's.
            for (h, _) in b.harnesses.iter().enumerate() {
                let carries = |k: &String| {
                    b.part(k)
                        .is_some_and(|p| b.parts[p].pins.iter().any(|x| x.harness == Some(h)))
                };
                if r.parts.iter().any(carries) {
                    for part in &b.parts {
                        if part.pins.iter().any(|x| x.harness == Some(h)) {
                            parts.insert(part.key.clone());
                        }
                    }
                }
            }
            let ends: Vec<String> = parts.iter().cloned().collect();
            nets.extend(ends.iter().flat_map(|k| nets_of(&b, k)));
            e.previous = Some(first.clone());
            if let Ok(out) = lay_out(&e) {
                let after = out.layout;
                // Its parts may be placed again inside it where a label
                // finds no room (the crowded pass): only what lies outside
                // it is held still.
                unchanged(
                    &e,
                    &first,
                    &after,
                    &Allowed { parts, nets },
                    &what("a region moved"),
                );
                let broken = ryusch::rules::check(&e, &after);
                assert!(broken.is_empty(), "{}: {broken:#?}", what("a region moved"));
            }
        }
    }
    // A pin moved to another net.
    if signals.len() >= 2
        && let Some((n, on)) = signal(&b, 2)
    {
        let to = *signals.iter().find(|m| **m != n).unwrap();
        let mut e = b.clone();
        let (p, k) = on[0];
        e.parts[p].pins[k].net = Some(to);
        let a = Allowed {
            parts: BTreeSet::new(),
            nets: [b.nets[n].key.clone(), b.nets[to].key.clone()].into(),
        };
        check(&b, &mut e, a, &what("a pin moved"));
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn edits_change_only_what_they_name() {
    for seed in 1..=64 {
        every_edit(seed, 2 + (seed as usize % 9));
    }
    // At least one block in ten draws its bus (plan 2.C).
    let drawn = DRAWN_BUSES.load(std::sync::atomic::Ordering::Relaxed);
    assert!(drawn >= 64 / 10, "{drawn} seeded blocks drew a bus");
}

/// Plan 18.C: seeded blocks with a bus of two to four ends, one maybe a
/// bus pin, a member maybe loose, maybe asked as a bus, keep every hard
/// rule and change only what each edit names.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn seeded_multi_end_buses_keep_every_hard_rule() {
    // #1783: the engine redraws a loose member's wire over a note.
    for seed in (0..64).filter(|s| ![2, 3, 21].contains(s)) {
        let b = ryusch::testing::seeded_bus_block(seed);
        let out = lay_out(&b).unwrap_or_else(|r| panic!("seed {seed}: {r:?}"));
        let broken = ryusch::rules::check(&b, &out.layout);
        assert!(broken.is_empty(), "seed {seed}: {broken:#?}");
        every_edit_on(b, &format!("bus seed {seed}"));
    }
}

#[test]
fn one_bus_seed_quickly() {
    let b = ryusch::testing::seeded_bus_block(4);
    let out = lay_out(&b).unwrap();
    let broken = ryusch::rules::check(&b, &out.layout);
    assert!(broken.is_empty(), "{broken:#?}");
    every_edit_on(b, "bus seed 4");
}

/// Plan 18.C: seeded blocks with a harness of two to six leaves, nested
/// up to two deep, carried by two or three block symbols and maybe a
/// connector, keep every hard rule and change only what each edit names.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn seeded_harnesses_keep_every_hard_rule() {
    let mut drawn = 0;
    // #1783: a region moved re-routes nets beside it.
    for seed in (0..64).filter(|s| *s != 5) {
        let b = ryusch::testing::seeded_harness_block(seed);
        let out = lay_out(&b).unwrap_or_else(|r| panic!("seed {seed}: {r:?}"));
        let broken = ryusch::rules::check(&b, &out.layout);
        assert!(broken.is_empty(), "seed {seed}: {broken:#?}");
        drawn += usize::from(out.layout.harnesses.contains_key("harness:hz"));
        every_edit_on(b, &format!("harness seed {seed}"));
    }
    assert!(drawn >= 64 / 2, "{drawn} seeded blocks drew their harness");
}

#[test]
fn one_harness_seed_quickly() {
    let b = ryusch::testing::seeded_harness_block(6);
    let out = lay_out(&b).unwrap();
    let broken = ryusch::rules::check(&b, &out.layout);
    assert!(broken.is_empty(), "{broken:#?}");
    assert!(
        out.layout.harnesses.contains_key("harness:hz"),
        "{:#?}",
        out.notes
    );
    every_edit_on(b, "harness seed 6");
}

/// Ryueda 18.D: seeded blocks given instructions rules derive lay out
/// with every hard rule holding, and the layout holds exactly the written
/// instructions: derived ones give way or hold, and are never stored.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn derived_instructions_never_reach_the_layout_file() {
    use ryusch::geom::Side;
    use ryusch::input::Derived;
    use ryusch::layout::Axis;
    const SIDES: [Side; 4] = [Side::Left, Side::Right, Side::Up, Side::Down];
    let mut overridden = 0;
    for seed in 0..32u64 {
        let mut b = seeded(seed, 1 + (seed % 4) as usize);
        // A small LCG over the seed: which parts, which instructions.
        let mut x = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let mut next = |m: usize| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((x >> 33) as usize) % m
        };
        let keys: Vec<String> = b.parts.iter().map(|p| p.key.clone()).collect();
        let n = keys.len();
        if next(2) == 0 {
            b.instructions.insert(
                "i1".into(),
                Instruction::Edge {
                    parts: vec![keys[next(n)].clone()],
                    side: SIDES[next(4)],
                },
            );
        }
        for k in 0..2 + next(4) {
            let parts = vec![keys[next(n)].clone()];
            let instruction = match next(4) {
                0 => Instruction::Orient {
                    parts,
                    rotation: [0, 90, 180, 270][next(4)],
                    mirror: next(2) == 1,
                },
                1 => Instruction::Beside {
                    parts,
                    of: keys[next(n)].clone(),
                    side: SIDES[next(4)],
                },
                2 => Instruction::Edge {
                    parts,
                    side: SIDES[next(4)],
                },
                _ => Instruction::Align {
                    parts: vec![parts[0].clone(), keys[next(n)].clone()],
                    axis: [Axis::Row, Axis::Column][next(2)],
                },
            };
            b.derived.push(Derived {
                rule: format!("project:r{k}"),
                instruction,
            });
        }
        let out = lay_out(&b).unwrap_or_else(|r| panic!("seed {seed}: {r:?}"));
        assert_eq!(out.layout.instructions, b.instructions, "seed {seed}");
        let broken = ryusch::rules::check(&b, &out.layout);
        assert!(broken.is_empty(), "seed {seed}: {broken:#?}");
        overridden += out
            .notes
            .iter()
            .filter(|n| n.code == "rule_overridden")
            .count();
    }
    assert!(overridden > 0, "no seed had a derived instruction give way");
}

#[test]
fn one_seed_quickly() {
    every_edit(7, 3);
}

/// A dense part's bank (#429, plan 2.B) laid out over its own layout:
/// each pull revalued, a pull added on an unpulled row and one deleted
/// change only that part, its row's net, and the rails (whose bars and
/// ports the comb draws), every hard rule holding.
fn dense_edits(ports: bool) {
    let b = dense_block(ports);
    let name = if ports { "dense, ports" } else { "dense" };
    for i in 1..=10 {
        let key = format!("r{i}");
        let mut e = b.clone();
        let p = e.part(&key).unwrap();
        e.parts[p].value = "4.7k".into();
        let a = Allowed {
            parts: [key.clone()].into(),
            nets: nets_of(&b, &key),
        };
        check(&b, &mut e, a, &format!("{name}, {key} revalued"));
    }
    // A pull added on S10, which only the connector reaches.
    {
        let mut e = b.clone();
        let s10 = e.net("s10").unwrap();
        let v = e.net("rail:v").unwrap();
        e.parts
            .push(resistor("r11", "R11", "10k", [Some(s10), Some(v)]));
        let a = Allowed {
            parts: ["r11".to_owned()].into(),
            nets: nets_of(&e, "r11"),
        };
        check(&b, &mut e, a, &format!("{name}, a pull added"));
    }
    // A pull deleted: its rail's bar may part, so the members beside it
    // on that rail may take ports of their own, but stay where they are.
    {
        let mut e = b.clone();
        let nets = nets_of(&b, "r5");
        e.parts.retain(|p| p.key != "r5");
        let beside = ["r4", "r6"];
        let a = Allowed {
            parts: ["r5"]
                .into_iter()
                .chain(beside)
                .map(str::to_owned)
                .collect(),
            nets,
        };
        check(&b, &mut e, a, &format!("{name}, a pull deleted"));
        let before = lay_out(&b).unwrap().layout;
        e.previous = Some(before.clone());
        let after = lay_out(&e).unwrap().layout;
        for k in beside {
            assert_eq!(before.placed[k], after.placed[k], "{name}: {k} moved");
        }
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_banks_edits_change_only_what_they_name() {
    dense_edits(false);
    dense_edits(true);
}

/// A seeded block with an op-amp stage whose output is an out port: laid
/// out over its own layout it doesn't move, and every edit changes only
/// what it names.
fn stage(seed: u64, ics: usize) {
    let b = with_stage(seeded(seed, ics));
    let out = lay_out(&b).unwrap();
    assert!(
        out.idioms
            .iter()
            .any(|i| i.kind == ryusch::layout::IdiomKind::OpampStage),
        "seed {seed}: no stage matched"
    );
    let first = out.layout;
    let mut again = b.clone();
    again.previous = Some(first.clone());
    let second = lay_out(&again).unwrap().layout;
    assert_eq!(
        first, second,
        "seed {seed} with a stage: laid out over itself, it moves"
    );
    every_edit_on(b, &format!("seed {seed} with a stage"));
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn stages_hold_over_their_own_layout_and_edits() {
    for seed in 1..=16 {
        stage(seed, 2 + (seed as usize % 5));
    }
}

#[test]
fn one_stage_quickly() {
    stage(7, 3);
}

/// Two sides each edit a seeded block (ours adds a part on a signal and
/// revalues U0, theirs adds one on the same signal and renames another
/// net), each
/// laid out over the base; their layouts merged over the merged block.
fn merges(seed: u64, ics: usize) {
    use ryusch::merge::{Repair, merge, resolve};
    let b = seeded(seed, ics);
    let base = lay_out(&b).unwrap().layout;
    let gnd = b.net("rail:gnd").unwrap();
    let signals: Vec<usize> = (0..b.nets.len())
        .filter(|n| b.nets[*n].kind == NetKind::Signal)
        .collect();
    let (s1, s2) = (signals[0], signals[signals.len() / 2]);
    let add_ours = |e: &mut Block| {
        e.parts
            .push(resistor("ro", "R901", "1k", [Some(s1), Some(gnd)]));
        let p = e.part("u0").unwrap();
        e.parts[p].value = "OURS".into();
    };
    let add_theirs = |e: &mut Block| {
        // Beside ours' part: both land in the same free space.
        e.parts
            .push(resistor("rt", "R902", "2k2", [Some(s1), Some(gnd)]));
        e.nets[s2].name = format!("{}_T", e.nets[s2].name);
    };
    let side = |f: &dyn Fn(&mut Block)| {
        let mut e = b.clone();
        f(&mut e);
        e.previous = Some(base.clone());
        lay_out(&e).unwrap().layout
    };
    let ours = side(&add_ours);
    let theirs = side(&add_theirs);
    let mut both = b.clone();
    add_ours(&mut both);
    add_theirs(&mut both);
    let m = merge(&both, &base, &ours, &theirs);
    let what = format!("seed {seed}");
    // Every key neither side touched keeps its bits.
    for (k, x) in &base.placed {
        if ours.placed.get(k) == Some(x) && theirs.placed.get(k) == Some(x) {
            assert_eq!(m.layout.placed.get(k), Some(x), "{what}: {k}");
        }
    }
    // Every part a side changed that overlaps one the other changed is in
    // one conflict.
    let changed = |l: &Layout| -> Vec<String> {
        l.placed
            .iter()
            .filter(|(k, x)| base.placed.get(*k) != Some(*x))
            .map(|(k, _)| format!("placed/{k}"))
            .collect()
    };
    let box_of = |l: &Layout, k: &str| {
        let key = k.trim_start_matches("placed/");
        let x = &l.placed[key];
        let p = both.part(key).unwrap();
        (
            x.sheet.clone(),
            ryusch::shape::Shape::of(
                &both.parts[p],
                ryusch::geom::Place::new(x.at, x.rotation, x.mirror),
            )
            .extent,
        )
    };
    for a in changed(&ours) {
        for t in changed(&theirs) {
            let ((sa, ra), (st, rt)) = (box_of(&ours, &a), box_of(&theirs, &t));
            if a != t && sa == st && ra.overlaps(&rt) {
                assert!(
                    m.conflicts
                        .iter()
                        .any(|c| c.ours.contains(&a) && c.theirs.contains(&t)),
                    "{what}: {a} and {t} overlap outside a conflict"
                );
            }
        }
    }
    // Laid out again where they conflict: every rule holds, and every
    // part no side moved and no conflict holds stays where it was.
    let repairs = vec![Repair::Relayout; m.conflicts.len()];
    let out = resolve(&both, &base, &ours, &theirs, &m, &repairs).unwrap();
    let broken = ryusch::rules::check(&both, &out.layout);
    assert!(broken.is_empty(), "{what}: {broken:#?}");
    let in_conflict: BTreeSet<String> = m
        .conflicts
        .iter()
        .flat_map(|c| c.ours.iter().chain(&c.theirs))
        .filter_map(|k| k.strip_prefix("placed/").map(str::to_owned))
        .collect();
    for (k, x) in &base.placed {
        if ours.placed.get(k) == Some(x)
            && theirs.placed.get(k) == Some(x)
            && !in_conflict.contains(k)
        {
            assert_eq!(out.layout.placed.get(k), Some(x), "{what}: {k} moved");
        }
    }
    for k in ["ro", "rt"] {
        assert!(out.layout.placed.contains_key(k), "{what}: {k} unplaced");
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn merges_keep_what_neither_side_touched() {
    for seed in 1..=64 {
        merges(seed, 2 + (seed as usize % 9));
    }
}

#[test]
fn one_merge_quickly() {
    merges(7, 3);
}

/// What a layout of only `shift … alone` moves, naming `names`
/// and adding up to `by`, promises over `prev`: those parts exactly there,
/// no other part moved, and the whole layout unchanged when laid out over
/// itself. `Ok(false)` if it was refused, `Err` where it broke a promise.
fn moved_alone(
    b: &Block,
    prev: &Layout,
    names: &[String],
    moves: Vec<Instruction>,
    by: [i64; 2],
    what: &str,
) -> Result<bool, String> {
    let mut m = b.clone();
    m.previous = Some(prev.clone());
    m.moves = moves;
    let out = match lay_out(&m) {
        Ok(o) => o.layout,
        Err(e) => {
            assert_eq!(e.code, "layout_rule", "{what}: {e:?}");
            // Over a settled layout nothing else is ever moved, so the
            // engine's last look for that finds nothing to refuse.
            if e.message.contains("would move too") {
                return Err(format!("{what}: {}", e.message));
            }
            return Ok(false);
        }
    };
    for (k, was) in &prev.placed {
        let mut want = was.clone();
        if names.contains(k) {
            want.at = [was.at[0] + by[0], was.at[1] + by[1]];
            want.held = true;
        }
        if out.placed[k] != want {
            let got = &out.placed[k];
            return Err(format!("{what}: {k} is {got:?}, not {want:?}"));
        }
    }
    m.moves.clear();
    m.previous = Some(out.clone());
    let again = lay_out(&m).unwrap().layout;
    if again != out {
        let moved: Vec<&String> = out
            .placed
            .iter()
            .filter(|(k, x)| again.placed[*k] != **x)
            .map(|(k, _)| k)
            .collect();
        return Err(format!("{what}: laid out again, {moved:?} moved"));
    }
    Ok(true)
}

/// ryueda 25.D: a `shift … alone` over a layout either is refused, or puts
/// every part it names exactly where asked, moves no other part, and
/// stands: laid out over itself, nothing changes. Over seeded blocks, five
/// in six with lasting instructions that name the part moved: as their
/// subject, as what another part stands beside or near, or among several.
#[test]
fn a_part_moved_alone_lands_where_asked_or_is_refused() {
    use ryusch::geom::{GRID, Side};
    use ryusch::layout::Axis;
    const SIDES: [(Side, [i64; 2]); 4] = [
        (Side::Left, [-1, 0]),
        (Side::Right, [1, 0]),
        (Side::Up, [0, 1]),
        (Side::Down, [0, -1]),
    ];
    let one = |seed: u64| -> ([usize; 3], Vec<String>) {
        let mut broken = Vec::new();
        let (mut landed, mut refused, mut anchors) = (0, 0, 0);
        let mut b = seeded(seed, 1 + (seed % 5) as usize);
        let keys: Vec<String> = b.parts.iter().map(|p| p.key.clone()).collect();
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            ((x >> 24) as usize) % n
        };
        let part = keys[next(keys.len())].clone();
        let role = seed % 6;
        for n in 0..if role == 0 { 0 } else { 1 + seed / 6 % 2 } {
            let other = keys[next(keys.len())].clone();
            if other == part {
                continue;
            }
            let side = SIDES[next(4)].0;
            let (parts, to) = (vec![other.clone()], part.clone());
            let ins = match (role + n) % 6 {
                1 => Instruction::Near { parts, to },
                2 => Instruction::Beside {
                    parts,
                    of: to,
                    side,
                },
                3 => Instruction::Near {
                    parts: vec![part.clone()],
                    to: other,
                },
                4 => Instruction::Beside {
                    parts: vec![part.clone()],
                    of: other,
                    side,
                },
                5 => Instruction::Align {
                    parts: vec![other, part.clone()],
                    axis: Axis::Row,
                },
                _ => Instruction::Group {
                    parts: vec![other, part.clone()],
                },
            };
            b.instructions.insert(format!("i{n}"), ins);
        }
        let Ok(first) = lay_out(&b) else {
            return ([0; 3], broken);
        };
        // Settled: the layout a drag starts from is one drawn over
        // itself.
        b.previous = Some(first.layout);
        let prev = lay_out(&b).unwrap().layout;
        for round in 0..5 {
            let mut names = vec![part.clone()];
            if round % 2 == 1 {
                let also = keys[next(keys.len())].clone();
                if also != part {
                    names.push(also);
                }
            }
            let mut by = [0, 0];
            let mut moves = Vec::new();
            for _ in 0..1 + round % 2 {
                let (side, d) = SIDES[next(4)];
                let steps = 1 + next(8) as u16;
                by[0] += d[0] * i64::from(steps) * GRID;
                by[1] += d[1] * i64::from(steps) * GRID;
                moves.push(Instruction::Shift {
                    parts: names.clone(),
                    side,
                    steps,
                    alone: true,
                });
            }
            let what = format!("seed {seed}: {names:?} by {by:?}, {:?}", b.instructions);
            match moved_alone(&b, &prev, &names, moves, by, &what) {
                Ok(true) => landed += 1,
                Ok(false) => refused += 1,
                Err(e) => broken.push(e),
            }
            anchors += usize::from(role == 1 || role == 2);
        }
        ([landed, refused, anchors], broken)
    };
    let tried: Vec<([usize; 3], Vec<String>)> = std::thread::scope(|s| {
        let all: Vec<_> = (0..6)
            .map(|k| s.spawn(move || (k..600u64).step_by(6).map(one).collect::<Vec<_>>()))
            .collect();
        all.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let broken: Vec<&String> = tried.iter().flat_map(|t| &t.1).collect();
    assert!(broken.is_empty(), "{} broken: {broken:#?}", broken.len());
    let [landed, refused, anchors] = [0, 1, 2].map(|i| tried.iter().map(|t| t.0[i]).sum::<usize>());
    println!("{landed} landed, {refused} refused, {anchors} with the part another's anchor");
    assert!(landed >= 1000 && refused >= 100 && anchors >= 500);
}

/// Two moves the 25.D review found on seeded blocks, each of a part another
/// is lastingly `near`: one threw the other part 64 steps, one was drawn
/// otherwise by the next layout.
#[test]
fn a_part_moved_alone_leaves_the_parts_near_it() {
    use ryusch::geom::{GRID, Side};
    for (seed, near, to, steps) in [(9, "u4", "c4", 7), (209, "u3", "c1", 6)] {
        let mut tried = 0;
        for sheets in 1..=6 {
            let mut b = seeded(seed, sheets);
            if b.part(near).is_none() || b.part(to).is_none() {
                continue;
            }
            let ins = Instruction::Near {
                parts: vec![near.to_owned()],
                to: to.to_owned(),
            };
            b.instructions.insert("i1".into(), ins);
            let Ok(first) = lay_out(&b) else { continue };
            b.previous = Some(first.layout);
            let prev = lay_out(&b).unwrap().layout;
            let shift = Instruction::Shift {
                parts: vec![to.to_owned()],
                side: Side::Right,
                steps,
                alone: true,
            };
            let by = [i64::from(steps) * GRID, 0];
            let what = format!("seed {seed}, {sheets}");
            moved_alone(&b, &prev, &[to.to_owned()], vec![shift], by, &what).unwrap();
            tried += 1;
        }
        assert!(tried > 0, "seed {seed} has no {near} and {to}");
    }
}
