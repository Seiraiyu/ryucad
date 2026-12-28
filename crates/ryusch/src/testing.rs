//! Test helpers: symbols drawn as KiCad's library draws them (our own
//! numbers), and seeded blocks for the property tests, the fuzz target
//! and the benchmarks.

use crate::geom::{GRID, Nm, Point, Side};
use crate::input::{Block, Fill, Graphic, Net, NetKind, Part, PartKind, Pin, PinKind};
use std::collections::BTreeMap;

const MIL: Nm = 25_400;

fn pin(
    number: &str,
    name: &str,
    at: Point,
    side: Side,
    length: Nm,
    kind: PinKind,
    net: Option<usize>,
) -> Pin {
    Pin {
        number: number.into(),
        name: name.into(),
        at,
        side,
        length,
        kind,
        net,
        nc: false,
        show_number: false,
        bus: None,
        harness: None,
        layers: Vec::new(),
    }
}

fn symbol(
    key: &str,
    prefix: &str,
    refdes: &str,
    value: &str,
    graphics: Vec<Graphic>,
    pins: Vec<Pin>,
) -> Part {
    Part {
        key: key.into(),
        kind: PartKind::Symbol {
            prefix: prefix.into(),
        },
        refdes: refdes.into(),
        value: value.into(),
        function: String::new(),
        text: crate::input::PartText::default(),
        graphics,
        pins,
    }
}

/// A resistor standing up, drawn as the US zigzag: pin 1 at the top.
pub fn resistor(key: &str, refdes: &str, value: &str, nets: [Option<usize>; 2]) -> Part {
    let zig: Vec<Point> = [
        (0, 100),
        (40, 83),
        (-40, 50),
        (40, 17),
        (-40, -17),
        (40, -50),
        (-40, -83),
        (0, -100),
    ]
    .iter()
    .map(|(x, y)| [x * MIL, y * MIL])
    .collect();
    symbol(
        key,
        "R",
        refdes,
        value,
        vec![Graphic::Polyline {
            points: zig,
            fill: Fill::None,
        }],
        vec![
            pin(
                "1",
                "",
                [0, 3 * GRID],
                Side::Up,
                GRID,
                PinKind::Passive,
                nets[0],
            ),
            pin(
                "2",
                "",
                [0, -3 * GRID],
                Side::Down,
                GRID,
                PinKind::Passive,
                nets[1],
            ),
        ],
    )
}

/// A capacitor standing up: pin 1 at the top.
pub fn capacitor(key: &str, refdes: &str, value: &str, nets: [Option<usize>; 2]) -> Part {
    symbol(
        key,
        "C",
        refdes,
        value,
        vec![
            Graphic::Polyline {
                points: vec![[-80 * MIL, 20 * MIL], [80 * MIL, 20 * MIL]],
                fill: Fill::None,
            },
            Graphic::Polyline {
                points: vec![[-80 * MIL, -20 * MIL], [80 * MIL, -20 * MIL]],
                fill: Fill::None,
            },
        ],
        vec![
            pin(
                "1",
                "",
                [0, 2 * GRID],
                Side::Up,
                2 * GRID - 20 * MIL,
                PinKind::Passive,
                nets[0],
            ),
            pin(
                "2",
                "",
                [0, -2 * GRID],
                Side::Down,
                2 * GRID - 20 * MIL,
                PinKind::Passive,
                nets[1],
            ),
        ],
    )
}

/// An LED pointing right: anode (1) left, cathode (2) right.
pub fn led(key: &str, refdes: &str, value: &str, nets: [Option<usize>; 2]) -> Part {
    symbol(
        key,
        "D",
        refdes,
        value,
        vec![
            Graphic::Polyline {
                points: vec![
                    [-50 * MIL, 50 * MIL],
                    [50 * MIL, 0],
                    [-50 * MIL, -50 * MIL],
                    [-50 * MIL, 50 * MIL],
                ],
                fill: Fill::None,
            },
            Graphic::Polyline {
                points: vec![[50 * MIL, 50 * MIL], [50 * MIL, -50 * MIL]],
                fill: Fill::None,
            },
        ],
        vec![
            pin(
                "1",
                "A",
                [-3 * GRID, 0],
                Side::Left,
                2 * GRID - 50 * MIL,
                PinKind::Passive,
                nets[0],
            ),
            pin(
                "2",
                "K",
                [3 * GRID, 0],
                Side::Right,
                2 * GRID - 50 * MIL,
                PinKind::Passive,
                nets[1],
            ),
        ],
    )
}

/// An IC: a box with `left` and `right` pins, `(name, kind, net)`, two
/// steps apart, numbered down the left and up the right.
pub fn ic(
    key: &str,
    refdes: &str,
    value: &str,
    left: &[(&str, PinKind, Option<usize>)],
    right: &[(&str, PinKind, Option<usize>)],
) -> Part {
    let rows = left.len().max(right.len()).max(1) as Nm;
    let widest = |list: &[(&str, PinKind, Option<usize>)]| {
        list.iter()
            .map(|(n, _, _)| crate::font::width(n, crate::font::SIZE))
            .max()
            .unwrap_or(0)
    };
    let w = ((widest(left) + widest(right) + 3 * GRID) / (2 * GRID) + 1) * 2 * GRID;
    let h = 2 * GRID * rows;
    let mut pins = Vec::new();
    let mut n = 1;
    for (i, (name, kind, net)) in left.iter().enumerate() {
        let mut p = pin(
            &n.to_string(),
            name,
            [-w / 2 - 3 * GRID, h / 2 - GRID - 2 * GRID * i as Nm],
            Side::Left,
            3 * GRID,
            *kind,
            *net,
        );
        p.show_number = true;
        pins.push(p);
        n += 1;
    }
    for (i, (name, kind, net)) in right.iter().enumerate().rev() {
        let mut p = pin(
            &n.to_string(),
            name,
            [w / 2 + 3 * GRID, h / 2 - GRID - 2 * GRID * i as Nm],
            Side::Right,
            3 * GRID,
            *kind,
            *net,
        );
        p.show_number = true;
        pins.push(p);
        n += 1;
    }
    symbol(
        key,
        "U",
        refdes,
        value,
        vec![Graphic::Rect {
            start: [-w / 2, h / 2],
            end: [w / 2, -h / 2],
            fill: Fill::Body,
        }],
        pins,
    )
}

/// A regulator as plan 2.D's template draws it: VIN and EN on the left,
/// VOUT on the right on the top row, GND below; nothing connected (#712).
pub fn regulator(key: &str, refdes: &str, value: &str) -> Part {
    let g = 2 * GRID;
    let mk = |n: &str, name: &str, at: Point, side: Side, kind: PinKind| {
        let mut p = pin(n, name, at, side, g, kind, None);
        p.show_number = true;
        p
    };
    symbol(
        key,
        "U",
        refdes,
        value,
        vec![Graphic::Rect {
            start: [-2 * g, 3 * g],
            end: [2 * g, -3 * g],
            fill: Fill::Body,
        }],
        vec![
            mk("1", "VIN", [-3 * g, 2 * g], Side::Left, PinKind::PowerIn),
            mk("2", "GND", [0, -4 * g], Side::Down, PinKind::PowerIn),
            mk("3", "VOUT", [3 * g, 2 * g], Side::Right, PinKind::PowerOut),
            mk("4", "EN", [-3 * g, g], Side::Left, PinKind::Input),
        ],
    )
}

/// A connector: one column of pins pointing left.
pub fn connector(key: &str, refdes: &str, nets: &[Option<usize>]) -> Part {
    let n = nets.len() as Nm;
    let mut p = symbol(
        key,
        "J",
        refdes,
        &format!("Conn_01x{:02}", nets.len()),
        vec![Graphic::Rect {
            start: [-GRID, GRID],
            end: [GRID, -2 * GRID * n + GRID],
            fill: Fill::Body,
        }],
        nets.iter()
            .enumerate()
            .map(|(i, net)| {
                pin(
                    &(i + 1).to_string(),
                    "",
                    [-3 * GRID, -2 * GRID * i as Nm],
                    Side::Left,
                    2 * GRID,
                    PinKind::Passive,
                    *net,
                )
            })
            .collect(),
    );
    for pin in &mut p.pins {
        pin.show_number = true;
    }
    p
}

/// A port of the block: its flag, one pin on `net`, as `schem::build`
/// makes ports (keyed `port:<id>`, named as written).
pub fn port(key: &str, name: &str, flow: crate::input::Flow, net: Option<usize>) -> Part {
    crate::shape::port_symbol(key, name, flow, net)
}

/// A net of the block.
pub fn net(key: &str, name: &str, kind: NetKind) -> Net {
    Net {
        key: key.into(),
        name: name.into(),
        kind,
        intent: String::new(),
    }
}

/// A small deterministic generator (SplitMix64).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.draw() % n.max(1)
    }
}

/// A seeded block of `ics` ICs, each with decoupling and pull-ups, joined
/// by signals, fed from a connector, on an A3 sheet less its margin.
pub fn seeded(seed: u64, ics: usize) -> Block {
    let mut rng = Rng::new(seed);
    let mut nets = vec![
        net("rail:vcc", "3V3", NetKind::Supply),
        net("rail:gnd", "GND", NetKind::Ground),
    ];
    let (vcc, gnd) = (Some(0), Some(1));
    let mut parts = Vec::new();
    let mut signals: Vec<usize> = Vec::new();
    let mut conn_nets = vec![vcc, gnd];
    // The first two ICs' sides, for a bus between them (plan 2.C).
    type PinList<'a> = Vec<(&'a str, PinKind, Option<usize>)>;
    let mut sides: Vec<(usize, PinList, PinList)> = Vec::new();
    for i in 0..ics {
        let ins = 2 + rng.below(4) as usize;
        let outs = 1 + rng.below(4) as usize;
        let mut left = vec![("VDD", PinKind::PowerIn, vcc)];
        let mut right = vec![("GND", PinKind::PowerIn, gnd)];
        for k in 0..ins {
            // An input: an earlier signal, or a new one from the connector.
            let n = if !signals.is_empty() && rng.below(3) > 0 {
                signals[rng.below(signals.len() as u64) as usize]
            } else {
                nets.push(net(
                    &format!("in{i}_{k}"),
                    &format!("IN{i}_{k}"),
                    NetKind::Signal,
                ));
                conn_nets.push(Some(nets.len() - 1));
                nets.len() - 1
            };
            left.push((["A", "B", "C", "D", "E", "F"][k], PinKind::Input, Some(n)));
        }
        for k in 0..outs {
            nets.push(net(
                &format!("out{i}_{k}"),
                &format!("OUT{i}_{k}"),
                NetKind::Signal,
            ));
            let n = nets.len() - 1;
            signals.push(n);
            right.push((["Q", "R", "S", "T"][k], PinKind::Output, Some(n)));
        }
        if rng.below(2) == 0 {
            nets.push(net(&format!("sda{i}"), &format!("SDA{i}"), NetKind::Signal));
            let n = nets.len() - 1;
            right.push(("SDA", PinKind::Bidirectional, Some(n)));
            parts.push(resistor(
                &format!("rp{i}"),
                &format!("R{}", 100 + i),
                "4k7",
                [vcc, Some(n)],
            ));
            conn_nets.push(Some(n));
        }
        if i < 2 {
            sides.push((parts.len(), left.clone(), right.clone()));
        }
        parts.push(ic(
            &format!("u{i}"),
            &format!("U{}", i + 1),
            "LOGIC",
            &left,
            &right,
        ));
        parts.push(capacitor(
            &format!("c{i}"),
            &format!("C{}", i + 1),
            "100n",
            [vcc, gnd],
        ));
    }
    conn_nets.truncate(12);
    parts.push(connector("j1", "J1", &conn_nets));
    // Every fifth seed of two ICs or more: a bus of four nets from the
    // first IC's right to the second's left (plan 2.C), drawn after the
    // rest, so other seeds keep their bits.
    let mut buses = Vec::new();
    if seed.is_multiple_of(5) && sides.len() == 2 {
        let first = nets.len();
        for k in 0..4 {
            nets.push(net(&format!("d{k}"), &format!("DATA{k}"), NetKind::Signal));
        }
        let names = ["D0", "D1", "D2", "D3"];
        for (s, (at, left, right)) in sides.iter_mut().enumerate() {
            for (k, name) in names.iter().enumerate() {
                let pin = (*name, PinKind::Bidirectional, Some(first + k));
                if s == 0 {
                    right.push(pin);
                } else {
                    left.push(pin);
                }
            }
            parts[*at] = ic(
                &format!("u{s}"),
                &format!("U{}", s + 1),
                "LOGIC",
                left,
                right,
            );
        }
        buses.push(crate::input::Bus {
            key: "bus:data".into(),
            name: "DATA".into(),
            members: (first..first + 4).collect(),
        });
    }
    Block {
        name: format!("Seeded {seed}"),
        sheet: [420_000_000 - 20_000_000, 297_000_000 - 20_000_000],
        parts,
        nets,
        buses,
        ..Block::default()
    }
}

/// `b` with an op-amp stage added: an amplifier whose inverting input
/// takes a resistor from the block's first signal net and a resistor and a
/// capacitor from its output, its non-inverting input on ground, its
/// output the block's out port `AMP_OUT`.
pub fn with_stage(mut b: Block) -> Block {
    let gnd = b.net("rail:gnd");
    let from = (0..b.nets.len()).find(|n| b.nets[*n].kind == NetKind::Signal);
    b.nets.push(net("amp_inn", "AMP_INN", NetKind::Signal));
    let inn = Some(b.nets.len() - 1);
    b.nets.push(net("port:amp_out", "AMP_OUT", NetKind::Signal));
    let out = Some(b.nets.len() - 1);
    b.parts.push(ic(
        "ua",
        "U90",
        "OPA",
        &[("IN-", PinKind::Input, inn), ("IN+", PinKind::Input, gnd)],
        &[("OUT", PinKind::Output, out)],
    ));
    b.parts.push(resistor("rf", "R90", "10k", [inn, out]));
    b.parts.push(capacitor("cf", "C90", "100p", [out, inn]));
    b.parts.push(resistor("ri", "R91", "1k", [from, inn]));
    b.parts.push(crate::shape::port_symbol(
        "port:amp_out",
        "AMP_OUT",
        crate::input::Flow::Out,
        out,
    ));
    b
}

/// The bytes, read one at a time: zeros once they run out.
struct Bytes<'a>(&'a [u8], usize);

impl Bytes<'_> {
    fn next(&mut self) -> usize {
        let b = self.0.get(self.1).copied().unwrap_or(0);
        self.1 += 1;
        usize::from(b)
    }
}

/// The block `check_bytes` lays out from `data` (plan 3.A split it out
/// for `check_fixpoint`): the seeded block, its instructions and moves,
/// regions and papers, stage asks, a bus or a note.
pub fn block_of(data: &[u8]) -> Block {
    built(data).0
}

/// [`block_of`], with where its first cursor stopped (`check_bytes` reads
/// on from there).
fn built(data: &[u8]) -> (Block, usize) {
    use crate::layout::{Axis, IdiomChoice, IdiomKind, Instruction, NetStyle};

    const SIDES: [Side; 4] = [Side::Left, Side::Right, Side::Up, Side::Down];

    let mut b = Bytes(data, 0);
    let seed = (b.next() as u64) << 8 | b.next() as u64;
    let ics = 1 + b.next() % 6;
    let mut block = crate::testing::seeded(seed, ics);
    let keys: Vec<String> = block.parts.iter().map(|p| p.key.clone()).collect();
    let nets: Vec<String> = block.nets.iter().map(|n| n.key.clone()).collect();
    let pick = |b: &mut Bytes| keys[b.next() % keys.len()].clone();
    let count = b.next() % 5;
    for i in 0..count {
        let parts = vec![pick(&mut b)];
        let ins = match b.next() % 11 {
            0 => Instruction::Sheet {
                parts,
                sheet: format!("Sheet {}", 1 + b.next() % 3),
            },
            1 => Instruction::Beside {
                parts,
                of: pick(&mut b),
                side: SIDES[b.next() % 4],
            },
            2 => Instruction::Near {
                parts,
                to: pick(&mut b),
            },
            3 => Instruction::Align {
                parts: vec![parts[0].clone(), pick(&mut b)],
                axis: if b.next() % 2 == 0 {
                    Axis::Row
                } else {
                    Axis::Column
                },
            },
            4 => Instruction::Group {
                parts: vec![parts[0].clone(), pick(&mut b)],
            },
            5 => Instruction::Edge {
                parts,
                side: SIDES[b.next() % 4],
            },
            6 => Instruction::Orient {
                parts,
                rotation: [0, 90, 180, 270][b.next() % 4],
                mirror: b.next() % 2 == 1,
            },
            7 => Instruction::Net {
                net: nets[b.next() % nets.len()].clone(),
                style: [NetStyle::Wire, NetStyle::Label, NetStyle::Port][b.next() % 3],
                bus: None,
                force: false,
            },
            8 => Instruction::Idiom {
                parts,
                kind: match b.next() % 3 {
                    0 => IdiomChoice::None,
                    k => IdiomChoice::Kind(IdiomKind::ALL[(k + b.next()) % IdiomKind::ALL.len()]),
                },
            },
            9 => Instruction::Flow { parts },
            // A shift is a move only.
            _ => Instruction::Shift {
                parts,
                side: SIDES[b.next() % 4],
                steps: 1 + (b.next() % 8) as u16,
                alone: false,
            },
        };
        if matches!(ins, Instruction::Shift { .. }) || b.next() % 4 == 0 {
            block.moves.push(ins);
        } else {
            block.instructions.insert(format!("i{}", i + 1), ins);
        }
    }
    // Plan 2.A, from the bytes past the 48th (so the replays of earlier
    // finds, all shorter, keep their cases): the A4/A3 series, and region,
    // region none and paper instructions.
    let mut tail = Bytes(data.get(48..).unwrap_or(&[]), 0);
    if tail.next() & 1 == 1 {
        let a4 = crate::input::Paper {
            size: "a4".into(),
            orientation: crate::layout::Orientation::Landscape,
            area: [277_000_000, 190_000_000],
        };
        let a3 = crate::input::Paper {
            size: "a3".into(),
            orientation: crate::layout::Orientation::Landscape,
            area: [400_000_000, 277_000_000],
        };
        block.sheet = a3.area;
        block.papers = vec![a4, a3];
    }
    const TITLES: [&str; 4] = ["Power", "Sensor", "Filter", "Misc"];
    for i in 0..tail.next() % 3 {
        let mut parts = Vec::new();
        for _ in 0..1 + tail.next() % 3 {
            parts.push(keys[tail.next() % keys.len()].clone());
        }
        let ins = match tail.next() % 3 {
            0 => Instruction::Region {
                title: TITLES[tail.next() % TITLES.len()].into(),
                parts,
            },
            1 => Instruction::RegionNone { parts },
            _ => Instruction::Paper {
                sheet: "s1".into(),
                size: ["a4", "a3"][tail.next() % 2].into(),
                orientation: None,
            },
        };
        block.instructions.insert(format!("r{}", i + 1), ins);
    }
    // Plan 2.B, from the bytes past the 80th: an op-amp stage, `text`,
    // networks and ports near a pin, and the stage's amplifier turned.
    let mut more = Bytes(data.get(80..).unwrap_or(&[]), 0);
    if more.next() & 1 == 1 {
        block = with_stage(block);
    }
    let keys: Vec<String> = block.parts.iter().map(|p| p.key.clone()).collect();
    // A pin of a part of three pins or more: what a network stands off.
    let wide: Vec<usize> = (0..block.parts.len())
        .filter(|p| block.parts[*p].pins.len() >= 3)
        .collect();
    let pin_of = |b: &mut Bytes| -> Option<String> {
        let part = &block.parts[*wide.get(b.next() % wide.len().max(1))?];
        let pin = part.pins.get(b.next() % part.pins.len().max(1))?;
        Some(format!("{}/{}", part.key, pin.number))
    };
    for i in 0..more.next() % 4 {
        let ins = match more.next() % 3 {
            0 => Instruction::Text {
                parts: vec![keys[more.next() % keys.len()].clone()],
                field: [
                    crate::layout::TextField::Refdes,
                    crate::layout::TextField::Value,
                    crate::layout::TextField::Both,
                ][more.next() % 3],
                side: SIDES[more.next() % 4],
            },
            1 => {
                // A network: two or three parts of two pins.
                let two: Vec<&String> = block
                    .parts
                    .iter()
                    .filter(|p| p.pins.len() == 2 && matches!(p.kind, PartKind::Symbol { .. }))
                    .map(|p| &p.key)
                    .collect();
                if two.is_empty() {
                    continue;
                }
                let mut parts = Vec::new();
                for _ in 0..2 + more.next() % 2 {
                    parts.push(two[more.next() % two.len()].clone());
                }
                parts.sort();
                parts.dedup();
                let Some(to) = pin_of(&mut more) else {
                    continue;
                };
                Instruction::Near { parts, to }
            }
            _ => {
                if block.part("ua").is_none() {
                    continue;
                }
                Instruction::Orient {
                    parts: vec!["ua".into()],
                    rotation: [0, 180][more.next() % 2],
                    mirror: more.next() % 2 == 1,
                }
            }
        };
        block.instructions.insert(format!("t{}", i + 1), ins);
    }
    // Plan 2.C, from the bytes past the 112th: a bus asked for by labels
    // or as a bus, or a note on the first region or the first sheet.
    let mut last = Bytes(data.get(112..).unwrap_or(&[]), 0);
    match last.next() {
        4 | 5 if !block.buses.is_empty() => {
            let style = if data.get(112) == Some(&4) {
                NetStyle::Label
            } else {
                NetStyle::Bus
            };
            block.instructions.insert(
                "b1".into(),
                Instruction::Net {
                    net: block.buses[0].key.clone(),
                    style,
                    bus: None,
                    force: false,
                },
            );
        }
        k @ (6 | 7) => {
            let len = last.next() % 41;
            let text: String = (0..len)
                .map(|_| {
                    let c = last.next() as u8;
                    if (0x20..0x7f).contains(&c) {
                        c as char
                    } else {
                        'x'
                    }
                })
                .collect();
            let on = if k == 6 { "region:r1" } else { "s1" };
            block.instructions.insert(
                "n1".into(),
                Instruction::Note {
                    on: on.into(),
                    text,
                },
            );
        }
        _ => {}
    }
    // Plan 3.A, from the 115th byte: the first region titled by its ID.
    if data.get(114).is_some_and(|b| b % 3 == 0) {
        block.instructions.insert(
            "t9".into(),
            Instruction::Title {
                region: "r1".into(),
                title: "Agent title".into(),
            },
        );
    }
    // Plan 18.B, from the bytes past the 128th (shorter finds keep their
    // cases): labels asked at a pin of a net or in the first region or
    // sheet, and grouped nets.
    if data.len() > 128 {
        let mut lb = Bytes(&data[128..], 0);
        for i in 0..lb.next() % 3 {
            let n = lb.next() % block.nets.len();
            let key = block.nets[n].key.clone();
            let ins = match lb.next() % 3 {
                0 => {
                    let pins: Vec<String> = block
                        .parts
                        .iter()
                        .flat_map(|p| {
                            p.pins
                                .iter()
                                .filter(|x| x.net == Some(n))
                                .map(move |x| format!("{}/{}", p.key, x.number))
                        })
                        .collect();
                    let Some(at) = pins.get(lb.next() % pins.len().max(1)).cloned() else {
                        continue;
                    };
                    Instruction::Label {
                        net: key,
                        at: Some(at),
                        side: [None, Some(Side::Left), Some(Side::Right)][lb.next() % 3],
                        within: None,
                    }
                }
                1 => Instruction::Label {
                    net: key,
                    at: None,
                    side: None,
                    within: Some(
                        if lb.next() % 2 == 0 {
                            "region:r1"
                        } else {
                            "s1"
                        }
                        .into(),
                    ),
                },
                _ => Instruction::Net {
                    net: key,
                    style: NetStyle::Grouped,
                    bus: None,
                    force: false,
                },
            };
            block.instructions.insert(format!("l{}", i + 1), ins);
        }
    }
    // Plan 18.C, from the bytes past the 160th: a bus of 2-8 members
    // with 2-4 ends, one maybe a bus pin, a member maybe loose, maybe
    // asked `net BUS bus`.
    if data.len() > 160 {
        let mut mb = Bytes(&data[160..], 0);
        let bytes = [0; 5].map(|_: usize| mb.next());
        add_bus_case(&mut block, bytes);
    }
    // Plan 18.C, from the bytes past the 165th: a harness of 2-6 leaves
    // nested 0-2 deep, with 2-3 ends, maybe a connector on the sheet.
    if data.len() > 165 {
        let mut hb = Bytes(&data[165..], 0);
        let bytes = [0; 4].map(|_: usize| hb.next());
        add_harness_case(&mut block, bytes);
    }
    // Ryueda 18.D, from the bytes past the 180th: 0-3 instructions rules
    // derive, which give way where they can't hold and are never stored.
    if data.len() > 180 {
        let mut db = Bytes(&data[180..], 0);
        let keys: Vec<String> = block.parts.iter().map(|p| p.key.clone()).collect();
        let pick = |b: &mut Bytes| keys[b.next() % keys.len()].clone();
        for n in 0..db.next() % 4 {
            let parts = vec![pick(&mut db)];
            let instruction = match db.next() % 4 {
                0 => Instruction::Orient {
                    parts,
                    rotation: [0, 90, 180, 270][db.next() % 4],
                    mirror: db.next() % 2 == 1,
                },
                1 => Instruction::Beside {
                    parts,
                    of: pick(&mut db),
                    side: SIDES[db.next() % 4],
                },
                2 => Instruction::Edge {
                    parts,
                    side: SIDES[db.next() % 4],
                },
                _ => Instruction::Align {
                    parts: vec![parts[0].clone(), pick(&mut db)],
                    axis: if db.next() % 2 == 0 {
                        Axis::Row
                    } else {
                        Axis::Column
                    },
                },
            };
            block.derived.push(crate::input::Derived {
                rule: format!("project:r{n}"),
                instruction,
            });
        }
    }
    // Ryueda 25.D, from the bytes past the 200th: parts moved alone.
    if data.len() > 200 {
        let mut ab = Bytes(&data[200..], 0);
        let keys: Vec<String> = block.parts.iter().map(|p| p.key.clone()).collect();
        for _ in 0..ab.next() % 3 {
            let parts = (0..1 + ab.next() % 2)
                .map(|_| keys[ab.next() % keys.len()].clone())
                .collect();
            block.moves.push(Instruction::Shift {
                parts,
                side: SIDES[ab.next() % 4],
                steps: 1 + (ab.next() % 8) as u16,
                alone: true,
            });
        }
    }
    (block, b.1)
}

/// The `schematic` fuzz target's case, from its bytes: a seeded block
/// (its size and seed from the bytes) and a batch of instructions and
/// moves over its parts and nets, laid out. Panics unless the result is
/// a typed refusal or a layout keeping every hard rule, the same bytes
/// lay out to the same bits twice, and laid out again over its own layout
/// after one part's value changes, every other part keeps its place and
/// text. `tests/fuzz_regressions.rs` replays what it found.
pub fn check_bytes(data: &[u8]) {
    let (block, at) = built(data);
    let mut b = Bytes(data, at);
    let out = match crate::engine::lay_out(&block) {
        Ok(o) => o,
        Err(r) => {
            assert!(
                matches!(r.code, "instruction_conflict" | "layout_rule"),
                "{r:?}"
            );
            return;
        }
    };
    let broken = crate::rules::check(&block, &out.layout);
    assert!(broken.is_empty(), "{broken:#?}");
    assert_eq!(crate::engine::lay_out(&block).unwrap().layout, out.layout);
    // One part revalued, over the layout: nothing else moves.
    let p = b.next() % block.parts.len();
    let mut edited = block.clone();
    edited.moves.clear();
    edited.parts[p].value.push('X');
    edited.previous = Some(out.layout.clone());
    let again = crate::engine::lay_out(&edited).unwrap();
    for (k, x) in &out.layout.placed {
        assert_eq!(again.layout.placed.get(k), Some(x), "{k} moved");
        if *k != edited.parts[p].key {
            assert_eq!(
                again.layout.text.get(k),
                out.layout.text.get(k),
                "{k}'s text moved"
            );
        }
    }
}

/// What a write and the next read see (design 519, plan 3.A): the block
/// from `data` laid out from nothing, then again over that with its moves
/// done; each layout reads back from the file's form (relative, through
/// JSON) as itself, and laid out over itself with nothing new asked it is
/// the same. A refused block is skipped (`check_bytes` judges refusals).
pub fn check_fixpoint(data: &[u8]) {
    let mut block = block_of(data);
    let Ok(first) = crate::engine::lay_out(&block) else {
        return;
    };
    let mut layouts = vec![first.layout];
    // A second batch over it: the moves again (a dry run's moves, the
    // write's held parts).
    if !block.moves.is_empty() {
        block.previous = Some(layouts[0].clone());
        if let Ok(o) = crate::engine::lay_out(&block) {
            layouts.push(o.layout);
        }
    }
    for (n, l) in layouts.iter().enumerate() {
        let file = serde_json::to_value(l.relative()).expect("a layout serializes");
        let read: crate::layout::Layout = serde_json::from_value(file).expect("and reads back");
        assert_eq!(
            &read.absolute(),
            l,
            "layout {n}: the file's form reads back otherwise"
        );
        let mut again = block.clone();
        again.previous = Some(l.clone());
        again.moves.clear();
        again.relayout = crate::input::Relayout::None;
        let o = crate::engine::lay_out(&again).expect("a layout laid out over itself is taken");
        assert_eq!(&o.layout, l, "layout {n}: laid out over itself it moved");
    }
}

/// A block for plan 2.C's off-sheet connectors: an IC and two resistors
/// on SIG in one region, a second IC on SIG asked onto another sheet.
pub fn leaving_block() -> Block {
    use crate::input::PinKind::Bidirectional as Bd;
    use crate::layout::Instruction;
    let mut b = Block {
        sheet: [400_000_000, 277_000_000],
        ..Default::default()
    };
    b.nets.push(net("sig", "SIG", NetKind::Signal));
    b.nets.push(net("o1", "O1", NetKind::Signal));
    b.nets.push(net("o2", "O2", NetKind::Signal));
    b.nets.push(net("o3", "O3", NetKind::Signal));
    b.parts.push(ic(
        "u1",
        "U1",
        "MCU",
        &[("A", Bd, Some(0)), ("B", Bd, Some(1)), ("C", Bd, Some(2))],
        &[("D", Bd, None)],
    ));
    b.parts.push(resistor("r1", "R1", "1k", [Some(0), Some(1)]));
    b.parts.push(resistor("r2", "R2", "1k", [Some(0), Some(2)]));
    b.parts.push(ic(
        "u2",
        "U2",
        "ADC",
        &[("IN", Bd, Some(0)), ("X", Bd, Some(3))],
        &[("Y", Bd, None)],
    ));
    b.instructions.insert(
        "i1".into(),
        Instruction::Sheet {
            parts: vec!["u2".into()],
            sheet: "Away".into(),
        },
    );
    b
}

/// Plan 18.C's multi-end bus case, from five bytes: `ends` (2-4),
/// `members` (2-8), whether one end is a bus pin, whether a member has a
/// loose pin, and whether the bus is asked `net BUS bus`. Appended to
/// `block` with keys of its own (`mb*`), so a seeded block keeps its
/// parts and nets.
pub fn add_bus_case(block: &mut Block, bytes: [usize; 5]) {
    use crate::input::{Bus, PinKind::Bidirectional as Bd};
    use crate::layout::{Instruction, NetStyle};
    let ends = 2 + bytes[0] % 3;
    let members = 2 + bytes[1] % 7;
    let bus_pin = bytes[2] % 2 == 1;
    let loose = bytes[3] % 2 == 1;
    let asked = bytes[4] % 2 == 1;
    let first = block.nets.len();
    for i in 0..members {
        block.nets.push(net(
            &format!("mbd{i}"),
            &format!("MB_D{i}"),
            NetKind::Signal,
        ));
    }
    let bi = block.buses.len();
    block.buses.push(Bus {
        key: "bus:mb".into(),
        name: "MB_D".into(),
        members: (first..first + members).collect(),
    });
    let names: Vec<String> = (0..members).map(|i| format!("D{i}")).collect();
    let side: Vec<(&str, PinKind, Option<usize>)> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), Bd, Some(first + i)))
        .collect();
    block.parts.push(ic("mbu0", "MBU0", "MCU", &[], &side));
    let plain = if bus_pin { ends - 2 } else { ends - 1 };
    for e in 0..plain {
        let key = format!("mbu{}", e + 1);
        let refdes = format!("MBU{}", e + 1);
        block.parts.push(ic(&key, &refdes, "MEM", &side, &[]));
    }
    if bus_pin {
        let mut sym = ic("mbk", "MBK", "Bank", &[("MB_D", Bd, None)], &[]);
        sym.kind = PartKind::Symbol { prefix: "K".into() };
        sym.pins[0].bus = Some(bi);
        block.parts.push(sym);
    }
    if loose {
        let n = block.nets.len();
        block.nets.push(net("mbx", "MB_X", NetKind::Signal));
        block
            .parts
            .push(resistor("mbr", "MBR", "10k", [Some(first), Some(n)]));
    }
    if asked {
        block.instructions.insert(
            "mb1".into(),
            Instruction::Net {
                net: "bus:mb".into(),
                force: false,
                style: NetStyle::Bus,
                bus: None,
            },
        );
    }
}

/// A seeded block with plan 18.C's multi-end bus case, its five bytes
/// from `seed`.
pub fn seeded_bus_block(seed: u64) -> Block {
    let mut r = Rng::new(seed ^ 0x018c_0b05);
    // The ICs `edits_change_only_what_they_name` takes for the seed, so
    // the block under the case is one that test holds stable.
    let mut block = seeded(seed, 2 + (seed % 9) as usize);
    let bytes = [0; 5].map(|_: usize| (r.draw() % 256) as usize);
    add_bus_case(&mut block, bytes);
    block
}

/// A block for plan 2.C's buses: four nets QSPI_SD0 to QSPI_SD3, a bus
/// of them, from an MCU's right side to a flash's left.
pub fn bus_block() -> Block {
    use crate::input::{Bus, PinKind::Bidirectional as Bd};
    let mut b = Block {
        sheet: [400_000_000, 277_000_000],
        ..Default::default()
    };
    for i in 0..4 {
        b.nets.push(net(
            &format!("d{i}"),
            &format!("QSPI_SD{i}"),
            NetKind::Signal,
        ));
    }
    b.buses.push(Bus {
        key: "bus:q".into(),
        name: "QSPI_SD".into(),
        members: vec![0, 1, 2, 3],
    });
    let side: Vec<(&str, PinKind, Option<usize>)> = ["IO0", "IO1", "IO2", "IO3"]
        .into_iter()
        .enumerate()
        .map(|(i, n)| (n, Bd, Some(i)))
        .collect();
    b.parts.push(ic("u1", "U1", "MCU", &[], &side));
    b.parts.push(ic("u2", "U2", "FLASH", &side, &[]));
    b
}

/// A block for plan 2.A's regions: a dense IC (U1, 10 pins) with a bypass
/// capacitor and a pull-up, a buck (U2 TPS54331 with L1 and C2 on its own
/// output rail), a connector (J1) on U1's D+, a loose RC on its own nets,
/// and a port.
pub fn regions_block() -> Block {
    use crate::input::{Flow, PinKind::*};
    let nets: Vec<Net> = vec![
        net("rail:v", "3V3", NetKind::Supply),     // 0
        net("rail:gnd", "GND", NetKind::Ground),   // 1
        net("sda", "SDA", NetKind::Signal),        // 2
        net("scl", "SCL", NetKind::Signal),        // 3
        net("sw", "SW", NetKind::Signal),          // 4
        net("rail:vin", "VIN", NetKind::Supply),   // 5
        net("dp", "D+", NetKind::Signal),          // 6
        net("f1", "F1", NetKind::Signal),          // 7
        net("f2", "F2", NetKind::Signal),          // 8
        net("rst", "RST", NetKind::Signal),        // 9
        net("rail:vout", "VOUT", NetKind::Supply), // 10
    ];
    let u1_left: Vec<(&str, PinKind, Option<usize>)> = vec![
        ("VDD", PowerIn, Some(0)),
        ("SDA", Bidirectional, Some(2)),
        ("SCL", Input, Some(3)),
        ("RST", Input, Some(9)),
        ("D+", Bidirectional, Some(6)),
    ];
    let u1_right: Vec<(&str, PinKind, Option<usize>)> = vec![
        ("GND", PowerIn, Some(1)),
        ("NC1", Passive, None),
        ("NC2", Passive, None),
        ("NC3", Passive, None),
        ("NC4", Passive, None),
    ];
    // An inductor: drawn as a resistor, its designator's letter L.
    let mut l1 = resistor("l1", "L1", "10u", [Some(4), Some(10)]);
    l1.kind = PartKind::Symbol { prefix: "L".into() };
    let mut j1 = connector("j1", "J1", &[Some(6), Some(1)]);
    j1.value = String::new();
    Block {
        parts: vec![
            ic("u1", "U1", "LAN8710A", &u1_left, &u1_right),
            capacitor("c1", "C1", "100n", [Some(0), Some(1)]),
            resistor("r1", "R1", "10k", [Some(0), Some(9)]),
            ic(
                "u2",
                "U2",
                "TPS54331",
                &[("VIN", PowerIn, Some(5))],
                &[("SW", Output, Some(4)), ("GND", PowerIn, Some(1))],
            ),
            l1,
            capacitor("c2", "C2", "22u", [Some(10), Some(1)]),
            j1,
            resistor("r9", "R9", "1k", [Some(7), Some(8)]),
            capacitor("c9", "C9", "1n", [Some(8), Some(1)]),
            port("port:a", "A", Flow::In, Some(7)),
        ],
        nets,
        sheet: [400_000_000, 277_000_000],
        ..Block::default()
    }
}

/// A dense part (#429's shape): a 24-pin IC whose right side's rows each
/// carry a signal, ten of them pulled, pull-ups and pull-downs
/// interleaved as the Ethernet PHY's are (from the top: up, up, up, down,
/// down, down, up, up, up, down), two of the pulled nets block ports
/// (`with_ports`), and one row (the ninth) with a capacitor to ground as
/// well. Nets: 0 the supply, 1 ground, 2.. one a row.
pub fn dense_block(with_ports: bool) -> Block {
    use crate::input::Flow;
    let ups = [
        true, true, true, false, false, false, true, true, true, false,
    ];
    let names: Vec<String> = (0..12).map(|i| format!("S{i}")).collect();
    let mut nets = vec![
        net("rail:v", "3V3", NetKind::Supply),
        net("rail:gnd", "GND", NetKind::Ground),
    ];
    for n in &names {
        nets.push(net(&n.to_lowercase(), n, NetKind::Signal));
    }
    let right: Vec<(&str, PinKind, Option<usize>)> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), PinKind::Bidirectional, Some(2 + i)))
        .collect();
    let left: Vec<(&str, PinKind, Option<usize>)> = vec![
        ("VDD", PinKind::PowerIn, Some(0)),
        ("GND", PinKind::PowerIn, Some(1)),
    ]
    .into_iter()
    .chain((0..10).map(|_| ("NC", PinKind::Passive, None)))
    .collect();
    let mut parts = vec![ic("u1", "U1", "PHY", &left, &right)];
    for (i, up) in ups.iter().enumerate() {
        let rail = if *up { Some(0) } else { Some(1) };
        parts.push(resistor(
            &format!("r{}", i + 1),
            &format!("R{}", i + 1),
            "10k",
            [Some(2 + i), rail],
        ));
    }
    parts.push(capacitor("c1", "C1", "100n", [Some(10), Some(1)]));
    // Two signals out of the block, each pulled: ports.
    if with_ports {
        parts.push(port("port:a", "S0", Flow::Bidirectional, Some(2)));
        parts.push(port("port:b", "S6", Flow::Bidirectional, Some(8)));
    }
    // The two unpulled rows go somewhere: a connector.
    parts.push(connector("j1", "J1", &[Some(12), Some(13)]));
    Block {
        parts,
        nets,
        sheet: [400_000_000, 277_000_000],
        ..Block::default()
    }
}

/// A one-symbol resistor network of `n` elements (prefix RN): element
/// `k` between pin `k` on the left and pin `2n + 1 - k` on the right,
/// level, two steps apart, top to bottom; `nets` gives each pin's net in
/// pin number order.
pub fn network(key: &str, refdes: &str, value: &str, nets: &[Option<usize>]) -> Part {
    let n = nets.len() / 2;
    let h = 2 * GRID * n as Nm;
    let mut pins = Vec::new();
    for (k, net) in nets[..n].iter().enumerate() {
        let y = h / 2 - GRID - 2 * GRID * k as Nm;
        pins.push(pin(
            &(k + 1).to_string(),
            "",
            [-3 * GRID, y],
            Side::Left,
            2 * GRID,
            PinKind::Passive,
            *net,
        ));
    }
    for k in (0..n).rev() {
        let y = h / 2 - GRID - 2 * GRID * k as Nm;
        let number = 2 * n - k;
        pins.push(pin(
            &number.to_string(),
            "",
            [3 * GRID, y],
            Side::Right,
            2 * GRID,
            PinKind::Passive,
            nets[number - 1],
        ));
    }
    pins.sort_by_key(|p| p.number.parse::<usize>().unwrap_or(0));
    symbol(
        key,
        "RN",
        refdes,
        value,
        vec![Graphic::Rect {
            start: [-GRID, h / 2],
            end: [GRID, -h / 2],
            fill: Fill::Body,
        }],
        pins,
    )
}

/// Plan 18.C's harness case: block symbol B with harness pin IO, and on
/// the sheet a harness connector of IO (a part whose one right pin
/// carries the harness whole, and whose left pins are its entries) with
/// entries SPI (for SPI.SCK) and LED1, wired to R1 and R2. The harness's
/// leaves are SPI.SCK, SPI.MOSI and LED1. `split` wires SPI.MOSI to R3 as
/// well, so SPI's entry splits into SPI.SCK and SPI.MOSI.
fn harness_case(split: bool) -> Block {
    use crate::input::{Harness, PinKind::Bidirectional as Bd};
    let mut b = Block {
        sheet: [400_000_000, 277_000_000],
        ..Default::default()
    };
    b.nets.push(net("sck", "SPI_SCK", NetKind::Signal)); // 0
    b.nets.push(net("mosi", "SPI_MOSI", NetKind::Signal)); // 1
    b.nets.push(net("led1", "LED1", NetKind::Signal)); // 2
    b.nets.push(net("rail:gnd", "GND", NetKind::Ground)); // 3
    b.harnesses.push(Harness {
        key: "harness:io".into(),
        name: "IO".into(),
        leaves: vec![
            ("SPI.SCK".into(), 0),
            ("SPI.MOSI".into(), 1),
            ("LED1".into(), 2),
        ],
    });
    let mut child = ic("b1", "B", "child", &[], &[("IO", Bd, None)]);
    child.kind = PartKind::Block;
    child.pins[0].harness = Some(0);
    b.parts.push(child);
    let entries: Vec<(&str, PinKind, Option<usize>)> = if split {
        vec![
            ("SPI.SCK", Bd, Some(0)),
            ("SPI.MOSI", Bd, Some(1)),
            ("LED1", Bd, Some(2)),
        ]
    } else {
        vec![("SPI", Bd, Some(0)), ("LED1", Bd, Some(2))]
    };
    let mut conn = ic("harness:io/1", "", "IO", &entries, &[("IO", Bd, None)]);
    let last = conn.pins.len() - 1;
    conn.pins[last].harness = Some(0);
    b.parts.push(conn);
    b.parts.push(resistor("r1", "R1", "1k", [Some(0), Some(3)]));
    b.parts.push(resistor("r2", "R2", "1k", [Some(2), Some(3)]));
    if split {
        b.parts.push(resistor("r3", "R3", "1k", [Some(1), Some(3)]));
    }
    b
}

/// [`harness_case`] with SPI one entry.
pub fn harness_sheet() -> Block {
    harness_case(false)
}

/// [`harness_case`] with SPI's leaves wired apart, so two entries.
pub fn harness_sheet_split() -> Block {
    harness_case(true)
}

/// Plan 18.C's seeded harness case, from four bytes: leaves (2-6),
/// nesting (0-2: how deep the leaves' paths are), ends (2-3: block
/// symbols carrying it by a harness pin), and whether a connector of it
/// sits on the sheet with an entry per leaf, each wired to a resistor.
/// Appended to `block` with keys of its own (`hz*`).
pub fn add_harness_case(block: &mut Block, bytes: [usize; 4]) {
    use crate::input::{Harness, PinKind::Bidirectional as Bd};
    let leaves = 2 + bytes[0] % 5;
    let depth = bytes[1] % 3;
    let ends = 2 + bytes[2] % 2;
    let connector = bytes[3] % 2 == 1;
    let first = block.nets.len();
    let mut paths = Vec::new();
    for i in 0..leaves {
        let mut path: Vec<String> = (0..depth).map(|d| format!("G{}", (i >> d) % 2)).collect();
        path.push(format!("L{i}"));
        paths.push((path.join("."), first + i));
        block
            .nets
            .push(net(&format!("hzn{i}"), &format!("HZ_{i}"), NetKind::Signal));
    }
    let hi = block.harnesses.len();
    block.harnesses.push(Harness {
        key: "harness:hz".into(),
        name: "HZ".into(),
        leaves: paths.clone(),
    });
    for e in 0..ends {
        let mut sym = ic(
            &format!("hzb{e}"),
            &format!("HZB{e}"),
            "child",
            &[],
            &[("HZ", Bd, None)],
        );
        sym.kind = PartKind::Block;
        sym.pins[0].harness = Some(hi);
        block.parts.push(sym);
    }
    if connector {
        let entries: Vec<(&str, PinKind, Option<usize>)> = paths
            .iter()
            .map(|(p, n)| (p.as_str(), Bd, Some(*n)))
            .collect();
        let mut conn = ic("harness:hz/1", "", "HZ", &entries, &[("HZ", Bd, None)]);
        let last = conn.pins.len() - 1;
        conn.pins[last].harness = Some(hi);
        block.parts.push(conn);
        let gnd = block.nets.len();
        block.nets.push(net("hzg", "HZ_G", NetKind::Signal));
        for i in 0..leaves {
            block.parts.push(resistor(
                &format!("hzr{i}"),
                &format!("HZR{i}"),
                "1k",
                [Some(first + i), Some(gnd)],
            ));
        }
    }
}

/// A seeded block with plan 18.C's harness case, its four bytes from
/// `seed`.
pub fn seeded_harness_block(seed: u64) -> Block {
    let mut r = Rng::new(seed ^ 0x018c_04a5);
    // The ICs `edits_change_only_what_they_name` takes for the seed, so
    // the block under the case is one that test holds stable.
    let mut block = seeded(seed, 2 + (seed % 9) as usize);
    let bytes = [0; 4].map(|_: usize| (r.draw() % 256) as usize);
    add_harness_case(&mut block, bytes);
    block
}

/// `block` with its nets' keys permuted (ryueda 23.F, #1747): the rails
/// among themselves and the signal nets among themselves, each net moved
/// in `nets` to the place of the net whose key it takes, and every index
/// that names a net (pins, layers, buses, harnesses) following it.
/// Ports keep theirs (a port's net key is its port part's key too). Each
/// permuted key is given a fresh form (`~<key>`, `rail:~<id>`) no part
/// or sheet is named, so mapping a layout back can't touch anything else;
/// the fresh forms keep the keys' order within each group. Answers the
/// block and the map from each new key to its net's old one.
pub fn net_keys_permuted(block: &Block, seed: u64) -> (Block, BTreeMap<String, String>) {
    let mut rng = Rng::new(seed ^ 0x06d3_1747);
    let group = |k: &str| {
        if k.starts_with("port:") {
            None
        } else if k.starts_with("rail:") {
            Some(0)
        } else {
            Some(1)
        }
    };
    let n = block.nets.len();
    let mut sigma: Vec<usize> = (0..n).collect();
    for g in [0, 1] {
        let at: Vec<usize> = (0..n)
            .filter(|i| group(&block.nets[*i].key) == Some(g))
            .collect();
        let mut to = at.clone();
        for i in (1..to.len()).rev() {
            let j = rng.below(i as u64 + 1) as usize;
            to.swap(i, j);
        }
        for (a, b) in at.iter().zip(&to) {
            sigma[*a] = *b;
        }
    }
    let fresh = |k: &str| match k.strip_prefix("rail:") {
        Some(id) => format!("rail:~{id}"),
        None if k.starts_with("port:") => k.to_owned(),
        None => format!("~{k}"),
    };
    let mut nets = block.nets.clone();
    let mut back = BTreeMap::new();
    for (i, net) in block.nets.iter().enumerate() {
        let mut x = net.clone();
        x.key = fresh(&block.nets[sigma[i]].key);
        if x.key != net.key {
            back.insert(x.key.clone(), net.key.clone());
        }
        nets[sigma[i]] = x;
    }
    let forward: BTreeMap<String, String> =
        back.iter().map(|(n, o)| (o.clone(), n.clone())).collect();
    let mut b = block.clone();
    b.nets = nets;
    for p in &mut b.parts {
        for pin in &mut p.pins {
            pin.net = pin.net.map(|k| sigma[k]);
            for l in &mut pin.layers {
                *l = l.map(|k| sigma[k]);
            }
        }
    }
    for bus in &mut b.buses {
        for m in &mut bus.members {
            *m = sigma[*m];
        }
    }
    for h in &mut b.harnesses {
        for (_, m) in &mut h.leaves {
            *m = sigma[*m];
        }
    }
    let ins = |i: &crate::layout::Instruction| -> crate::layout::Instruction {
        let mut v = serde_json::to_value(i).unwrap();
        keys_mapped(&mut v, &forward);
        serde_json::from_value(v).unwrap()
    };
    for i in b.instructions.values_mut() {
        *i = ins(i);
    }
    for i in &mut b.moves {
        *i = ins(i);
    }
    for d in &mut b.derived {
        d.instruction = ins(&d.instruction);
    }
    if let Some(l) = &mut b.previous {
        let mut v = serde_json::to_value(&*l).unwrap();
        keys_mapped(&mut v, &forward);
        *l = serde_json::from_value(v).unwrap();
    }
    (b, back)
}

/// Every string in `v`, and every object member's name, that `map` names,
/// replaced by what it maps to.
pub fn keys_mapped(v: &mut serde_json::Value, map: &BTreeMap<String, String>) {
    use serde_json::Value;
    match v {
        Value::String(s) => {
            if let Some(t) = map.get(s.as_str()) {
                *s = t.clone();
            }
        }
        Value::Array(a) => {
            for x in a {
                keys_mapped(x, map);
            }
        }
        Value::Object(o) => {
            let old = std::mem::take(o);
            for (k, mut x) in old {
                keys_mapped(&mut x, map);
                o.insert(map.get(&k).cloned().unwrap_or(k), x);
            }
        }
        _ => {}
    }
}

/// Whether `b` with its net keys permuted by `seed` draws and lints as
/// `b` does, keys mapped back; else the first thing that differs.
pub fn permuted_draws_the_same(b: &Block, seed: u64) -> Result<(), String> {
    let (p, back) = net_keys_permuted(b, seed);
    let one = crate::engine::lay_out(b).map_err(|e| format!("{e:?}"));
    let two = crate::engine::lay_out(&p).map_err(|e| format!("{e:?}"));
    let (one, two) = match (one, two) {
        (Ok(a), Ok(b)) => (a, b),
        (a, b) => {
            return if a.is_err() == b.is_err() {
                Ok(())
            } else {
                Err(format!("one refused: {:?} / {:?}", a.err(), b.err()))
            };
        }
    };
    let json = |v: serde_json::Value| -> serde_json::Value {
        let mut v = v;
        keys_mapped(&mut v, &back);
        v
    };
    let a = serde_json::to_value(&one.layout).unwrap();
    let c = json(serde_json::to_value(&two.layout).unwrap());
    if a != c {
        let a = a.as_object().cloned().unwrap_or_default();
        let c = c.as_object().cloned().unwrap_or_default();
        let moved: Vec<&String> = a
            .keys()
            .chain(c.keys())
            .filter(|k| a.get(*k) != c.get(*k))
            .collect();
        return Err(format!("the layouts differ in {moved:?}"));
    }
    let (f1, s1) = crate::lint::lint(b, &one);
    let (f2, s2) = crate::lint::lint(&p, &two);
    if s1 != s2 {
        return Err(format!(
            "the scores differ: {:?} / {:?}",
            s1.iter().map(|s| s.score).collect::<Vec<_>>(),
            s2.iter().map(|s| s.score).collect::<Vec<_>>()
        ));
    }
    // The same findings: each one's refs, and the list, in an order of
    // their own (lint lists them by key, and the keys differ).
    let set = |v: serde_json::Value| -> Vec<String> {
        let mut out: Vec<String> = v
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| {
                let mut f = f.clone();
                if let Some(r) = f["refs"].as_array_mut() {
                    r.sort_by_key(|x| x.to_string());
                }
                f.to_string()
            })
            .collect();
        out.sort();
        out
    };
    let (g1, g2) = (
        set(serde_json::to_value(&f1).unwrap()),
        set(json(serde_json::to_value(&f2).unwrap())),
    );
    if g1 != g2 {
        let only: Vec<&String> = g1.iter().filter(|f| !g2.contains(f)).collect();
        let other: Vec<&String> = g2.iter().filter(|f| !g1.contains(f)).collect();
        return Err(format!("the findings differ: {only:?} / {other:?}"));
    }
    Ok(())
}
