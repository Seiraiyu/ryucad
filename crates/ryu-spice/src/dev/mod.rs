//! The devices, and the builder that turns a flat circuit into them
//! with their unknowns and states assigned.
//!
//! `build` works in two passes. The first builds, in element order,
//! every device that names no other element (`R C L V I`, and later
//! `E G D Q M S T`), assigning each its branch currents (`Var`s after
//! the nodes, `flat.nodes.len()..`) and state slots as it goes, and
//! recording every branch in a `Branches` lookup (with, for inductors,
//! their flux state and inductance). The second builds, in element
//! order, the devices that name another element's branch (`K F H W B`:
//! `names_others`), resolving the names through that lookup, and
//! assigns their own branches and states after all the first pass's.
//! So a device of the second pass loads after every device it names
//! (a `K` after both its inductors), and may name any device of the
//! first pass, or one of the second pass written before it.
//!
//! A later part adds a device by adding a match arm: in the first pass
//! for a device that names nothing, in `second_pass` for one that names
//! others, resolving each name with `Branches::source` (a controlling
//! current) or `Branches::inductor` (a coupled inductor), which refuse
//! an unknown name with `Error::Undefined`.

pub mod bjt;
pub mod controlled;
pub mod coupled;
pub mod diode;
pub mod junction;
pub mod line;
pub mod mos;
pub mod mos1;
pub mod mos2;
pub mod mos3;
pub mod params;
pub mod passive;
pub mod source;
pub mod switch;

use crate::Error;
use crate::circuit::{Flat, FlatElement, FlatKind};
use crate::core::{Device, Limits, Var};
use bjt::Bjt;
use controlled::{Behavioural, Cccs, Ccvs, Vccs, Vcvs};
use coupled::Mutual;
use diode::Diode;
use junction::Temps;
use line::Line;
use mos::Mosfet;
use passive::{Capacitor, Inductor, Resistor};
use source::{Isource, Vsource};
use std::collections::BTreeMap;
use switch::{Control, Switch, SwitchModel};

/// The model parameters a device of a kind takes ([`params::known`]).
pub use params::known as known_params;

/// A flat circuit's devices, ready to load.
pub struct Built {
    /// In load order: the first pass's, then the second's.
    pub devices: Vec<Box<dyn Device>>,
    /// Each `Var`'s name: `"0"` for ground, `"v(<node>)"` for a node,
    /// `"i(<element>)"` for a branch (`"i(<element>#2)"` for a device's
    /// second, and so on).
    pub unknowns: Vec<String>,
    /// State slots in all.
    pub states: usize,
}

/// What a mutual inductance reads of an inductor it couples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InductorRef {
    /// Its branch current.
    pub branch: Var,
    /// Its flux's state slot (the flux's derivative is the next).
    pub flux: usize,
    /// Henries.
    pub inductance: f64,
}

/// Flat element names to their first branch, for the devices that name
/// another element's branch.
#[derive(Clone, Debug, Default)]
pub struct Branches {
    branches: BTreeMap<String, Var>,
    inductors: BTreeMap<String, InductorRef>,
}

impl Branches {
    /// The first branch current of the element `name` (case-insensitive),
    /// if it has one.
    pub fn branch(&self, name: &str) -> Option<Var> {
        self.branches.get(&name.to_ascii_lowercase()).copied()
    }

    /// The controlling current that `element` names (`F`, `H`, `W`,
    /// `I()` in `B`): `Error::Undefined` (`source`) when no element of
    /// that name has a branch.
    pub fn source(&self, element: &FlatElement, name: &str) -> Result<Var, Error> {
        self.branch(name).ok_or_else(|| Error::Undefined {
            line: element.line,
            what: "source",
            name: name.to_owned(),
            file: None,
        })
    }

    /// The inductor that `element` (a `K`) couples: `Error::Undefined`
    /// (`inductor`) when no inductor has that name.
    pub fn inductor(&self, element: &FlatElement, name: &str) -> Result<InductorRef, Error> {
        self.inductors
            .get(&name.to_ascii_lowercase())
            .copied()
            .ok_or_else(|| Error::Undefined {
                line: element.line,
                what: "inductor",
                name: name.to_owned(),
                file: None,
            })
    }
}

/// Whether `kind` names another element's branch, and so is built in
/// the second pass.
pub fn names_others(kind: &FlatKind) -> bool {
    matches!(
        kind,
        FlatKind::K { .. }
            | FlatKind::F { .. }
            | FlatKind::H { .. }
            | FlatKind::W { .. }
            | FlatKind::B { .. }
    )
}

/// The element letter of `kind`.
pub fn letter(kind: &FlatKind) -> char {
    match kind {
        FlatKind::R { .. } => 'R',
        FlatKind::C { .. } => 'C',
        FlatKind::L { .. } => 'L',
        FlatKind::K { .. } => 'K',
        FlatKind::V { .. } => 'V',
        FlatKind::I { .. } => 'I',
        FlatKind::E { .. } => 'E',
        FlatKind::F { .. } => 'F',
        FlatKind::G { .. } => 'G',
        FlatKind::H { .. } => 'H',
        FlatKind::B { .. } => 'B',
        FlatKind::D { .. } => 'D',
        FlatKind::Q { .. } => 'Q',
        FlatKind::M { .. } => 'M',
        FlatKind::S { .. } => 'S',
        FlatKind::W { .. } => 'W',
        FlatKind::T { .. } => 'T',
    }
}

/// The refusal of an element whose device isn't built yet.
fn unsupported(e: &FlatElement) -> Error {
    Error::Unsupported {
        line: e.line,
        what: format!("{} elements (a later 12.B task)", letter(&e.kind)),
        file: None,
    }
}

struct Builder {
    devices: Vec<Box<dyn Device>>,
    unknowns: Vec<String>,
    states: usize,
    branches: Branches,
}

impl Builder {
    /// Assigns `d` its internal nodes, then its branches, then its
    /// states after those already placed, names its unknowns and records
    /// its first branch in the lookup.
    fn place(&mut self, d: &mut dyn Device) {
        let internal = d.internal_nodes();
        if !internal.is_empty() {
            d.set_internal_nodes(self.unknowns.len());
            for s in internal {
                self.unknowns.push(format!("v({}#{s})", d.name()));
            }
        }
        d.set_branches(self.unknowns.len());
        for k in 0..d.branches() {
            self.unknowns.push(if k == 0 {
                format!("i({})", d.name())
            } else {
                format!("i({}#{})", d.name(), k + 1)
            });
        }
        d.set_states(self.states);
        self.states += d.states();
        if let Some(b) = d.branch() {
            self.branches.branches.insert(d.name().to_owned(), b);
        }
    }

    fn push(&mut self, mut d: Box<dyn Device>) {
        self.place(d.as_mut());
        self.devices.push(d);
    }
}

/// The devices of `flat`, for any analysis but a transient with `uic`.
pub fn build(flat: &Flat, limits: &Limits) -> Result<Built, Error> {
    build_with(flat, limits, false)
}

/// The devices of `flat`; with `uic`, capacitors and inductors start a
/// transient from their `ic` (the starting load is `Mode::TranOp`).
/// More than `limits.elements` elements is `Error::CapExceeded`.
pub fn build_with(flat: &Flat, limits: &Limits, uic: bool) -> Result<Built, Error> {
    if flat.elements.len() as u64 > limits.elements {
        return Err(Error::CapExceeded {
            cap: "elements",
            limit: limits.elements,
        });
    }
    let mut unknowns = vec!["0".to_owned()];
    unknowns.extend(flat.nodes.iter().skip(1).map(|n| format!("v({n})")));
    let mut b = Builder {
        devices: Vec::with_capacity(flat.elements.len()),
        unknowns,
        states: 0,
        branches: Branches::default(),
    };
    let mut later = Vec::new();
    for e in &flat.elements {
        if names_others(&e.kind) {
            later.push(e);
            continue;
        }
        let device: Box<dyn Device> = match &e.kind {
            FlatKind::R { a, b: bb, r } => Box::new(Resistor::new(&e.name, *a, *bb, *r)?),
            FlatKind::C { a, b: bb, c, ic } => {
                Box::new(Capacitor::new(&e.name, *a, *bb, *c, *ic)?.with_uic(uic))
            }
            FlatKind::L { a, b: bb, l, ic } => {
                let mut ind = Inductor::new(&e.name, *a, *bb, *l, *ic)?.with_uic(uic);
                b.place(&mut ind);
                b.branches.inductors.insert(
                    e.name.clone(),
                    InductorRef {
                        branch: ind.branch_var(),
                        flux: ind.flux_state(),
                        inductance: ind.inductance(),
                    },
                );
                b.devices.push(Box::new(ind));
                continue;
            }
            FlatKind::V { p, n, src } => Box::new(Vsource::new(&e.name, *p, *n, src)),
            FlatKind::I { p, n, src } => Box::new(Isource::new(&e.name, *p, *n, src)),
            FlatKind::E { p, n, cp, cn, gain } => {
                Box::new(Vcvs::new(&e.name, *p, *n, *cp, *cn, *gain)?)
            }
            FlatKind::G { p, n, cp, cn, gain } => {
                Box::new(Vccs::new(&e.name, *p, *n, *cp, *cn, *gain)?)
            }
            FlatKind::S {
                p,
                n,
                cp,
                cn,
                model,
                on,
            } => Box::new(Switch::new(
                &e.name,
                *p,
                *n,
                Control::Voltage(*cp, *cn),
                SwitchModel::read(&e.name, model, false)?,
                *on,
            )),
            FlatKind::T {
                a1,
                b1,
                a2,
                b2,
                z0,
                td,
            } => Box::new(Line::new(&e.name, *a1, *b1, *a2, *b2, *z0, *td)?),
            FlatKind::D {
                a,
                k,
                model,
                area,
                off,
                ic,
            } => Box::new(
                Diode::new(&e.name, *a, *k, model, *area, *off, *ic, Temps::of(flat))?
                    .with_uic(uic),
            ),
            FlatKind::Q {
                c,
                b: base,
                e: emitter,
                s,
                model,
                area,
                off,
            } => Box::new(
                Bjt::new(
                    &e.name,
                    [*c, *base, *emitter, *s],
                    model,
                    *area,
                    *off,
                    Temps::of(flat),
                )?
                .with_uic(uic),
            ),
            FlatKind::M {
                d,
                g,
                s,
                b: bulk,
                model,
                geometry,
                off,
            } => Box::new(
                Mosfet::new(
                    &e.name,
                    [*d, *g, *s, *bulk],
                    model,
                    geometry,
                    *off,
                    Temps::of(flat),
                )?
                .with_uic(uic),
            ),
            _ => return Err(unsupported(e)),
        };
        b.push(device);
    }
    for e in later {
        let device = second_pass(e, &b.branches, &flat.nodes)?;
        b.push(device);
    }
    Ok(Built {
        devices: b.devices,
        unknowns: b.unknowns,
        states: b.states,
    })
}

/// A device that names other elements' branches, its names resolved
/// through `branches` (and a `B`'s `V()` names through `nodes`, the
/// flat circuit's node names by index).
fn second_pass(
    e: &FlatElement,
    branches: &Branches,
    nodes: &[String],
) -> Result<Box<dyn Device>, Error> {
    Ok(match &e.kind {
        FlatKind::F { p, n, vname, gain } => Box::new(Cccs::new(
            &e.name,
            *p,
            *n,
            branches.source(e, vname)?,
            *gain,
        )?),
        FlatKind::H { p, n, vname, gain } => Box::new(Ccvs::new(
            &e.name,
            *p,
            *n,
            branches.source(e, vname)?,
            *gain,
        )?),
        FlatKind::B {
            p,
            n,
            voltage,
            expr,
        } => Box::new(Behavioural::new(
            &e.name,
            *p,
            *n,
            *voltage,
            expr,
            &|name| nodes.iter().position(|x| x == name),
            &|name| branches.branch(name),
        )?),
        FlatKind::K { l1, l2, k } => Box::new(Mutual::new(
            &e.name,
            branches.inductor(e, l1)?,
            branches.inductor(e, l2)?,
            *k,
        )?),
        FlatKind::W {
            p,
            n,
            vname,
            model,
            on,
        } => Box::new(Switch::new(
            &e.name,
            *p,
            *n,
            Control::Current(branches.source(e, vname)?),
            SwitchModel::read(&e.name, model, true)?,
            *on,
        )),
        _ => return Err(unsupported(e)),
    })
}

/// Helpers for devices' own tests: a device loaded at an iterate as
/// Newton loads it, and asked its convergence test there.
#[cfg(test)]
pub(crate) mod testing {
    use crate::core::{Conv, Device, Init, Integration, Load, Mode, Sink};
    use crate::matrix::Pattern;

    /// `d`'s states after loading it at `x` (in `Dc`, `Init::Float`)
    /// until no limiter moves a voltage, at most 50 loads.
    pub(crate) fn settle(d: &dyn Device, x: &[f64]) -> Vec<f64> {
        let mut states = vec![0.0; d.states()];
        let zeros = states.clone();
        let mut pattern = Pattern::new(x.len() - 1);
        for _ in 0..50 {
            let mut ctx = Load {
                sink: Sink::Pattern(&mut pattern),
                x,
                state0: &mut states,
                state1: &zeros,
                state2: &zeros,
                mode: Mode::Dc,
                init: Init::Float,
                time: 0.0,
                tstep: 0.0,
                tstop: 0.0,
                integration: Integration::default(),
                gmin: 1e-12,
                src_factor: 1.0,
                temp: 300.15,
                unconverged: None,
            };
            d.load(&mut ctx);
            let settled = ctx.unconverged.is_none();
            if settled {
                return states;
            }
        }
        panic!("{} never settled at {x:?}", d.name());
    }

    /// `d.conv_test` at `x` against `states`, at SPICE3's tolerances.
    pub(crate) fn conv(d: &dyn Device, x: &[f64], states: &[f64]) -> bool {
        d.conv_test(&Conv {
            x,
            state0: states,
            time: 0.0,
            gmin: 1e-12,
            reltol: 1e-3,
            abstol: 1e-12,
            vntol: 1e-6,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::SourceValues;

    fn el(name: &str, line: usize, kind: FlatKind) -> FlatElement {
        FlatElement {
            name: name.into(),
            line,
            kind,
        }
    }

    fn flat(nodes: &[&str], elements: Vec<FlatElement>) -> Flat {
        Flat {
            nodes: nodes.iter().map(|n| n.to_string()).collect(),
            elements,
            warnings: Vec::new(),
            temp: 27.0,
            tnom: 27.0,
        }
    }

    #[test]
    fn a_zero_resistance_is_invalid() {
        let f = flat(
            &["0", "a"],
            vec![el("r1", 1, FlatKind::R { a: 1, b: 0, r: 0.0 })],
        );
        assert!(matches!(
            build(&f, &Limits::default()),
            Err(Error::Invalid { element, .. }) if element == "r1"
        ));
    }

    #[test]
    fn a_named_source_must_exist() {
        let f = flat(
            &["0", "a"],
            vec![el(
                "f1",
                9,
                FlatKind::F {
                    p: 1,
                    n: 0,
                    vname: "vx".into(),
                    gain: 2.0,
                },
            )],
        );
        assert_eq!(
            build(&f, &Limits::default()).err(),
            Some(Error::Undefined {
                line: 9,
                what: "source",
                name: "vx".into(),
                file: None,
            })
        );
    }

    #[test]
    fn the_lookup_finds_inductors_and_sources() {
        let e = el("k1", 5, FlatKind::R { a: 0, b: 0, r: 1.0 });
        let mut b = Branches::default();
        b.branches.insert("v1".into(), 4);
        b.inductors.insert(
            "l1".into(),
            InductorRef {
                branch: 3,
                flux: 0,
                inductance: 1e-3,
            },
        );
        assert_eq!(b.source(&e, "V1"), Ok(4));
        assert_eq!(b.inductor(&e, "L1").map(|i| i.branch), Ok(3));
        assert!(matches!(
            b.inductor(&e, "v1"),
            Err(Error::Undefined {
                what: "inductor",
                ..
            })
        ));
    }

    fn dc(v: f64) -> SourceValues {
        SourceValues {
            dc: v,
            ..SourceValues::default()
        }
    }

    #[test]
    fn branches_and_states_follow_the_elements() {
        let f = flat(
            &["0", "a", "b"],
            vec![
                el("r1", 1, FlatKind::R { a: 1, b: 2, r: 1e3 }),
                el(
                    "l1",
                    2,
                    FlatKind::L {
                        a: 2,
                        b: 0,
                        l: 1e-3,
                        ic: None,
                    },
                ),
                el(
                    "c1",
                    3,
                    FlatKind::C {
                        a: 2,
                        b: 0,
                        c: 1e-6,
                        ic: None,
                    },
                ),
                el(
                    "v1",
                    4,
                    FlatKind::V {
                        p: 1,
                        n: 0,
                        src: dc(1.0),
                    },
                ),
            ],
        );
        let built = build(&f, &Limits::default()).unwrap();
        assert_eq!(built.unknowns, ["0", "v(a)", "v(b)", "i(l1)", "i(v1)"]);
        assert_eq!(built.states, 4);
        let names: Vec<&str> = built.devices.iter().map(|d| d.name()).collect();
        assert_eq!(names, ["r1", "l1", "c1", "v1"]);
        assert_eq!(built.devices[1].branch(), Some(3));
        assert_eq!(built.devices[3].branch(), Some(4));
    }

    /// A device with internal nodes: two, then one branch.
    struct Inner {
        first: Var,
        branch: Var,
    }

    impl Device for Inner {
        fn name(&self) -> &str {
            "x1.q1"
        }

        fn internal_nodes(&self) -> Vec<&'static str> {
            vec!["base", "emitter"]
        }

        fn set_internal_nodes(&mut self, first: Var) {
            self.first = first;
        }

        fn branches(&self) -> usize {
            1
        }

        fn set_branches(&mut self, first: Var) {
            self.branch = first;
        }

        fn load(&self, _ctx: &mut crate::core::Load) {}

        fn ac_load(&self, _ctx: &mut crate::core::AcLoad) {}
    }

    #[test]
    fn internal_nodes_come_before_a_devices_branches() {
        let mut b = Builder {
            devices: Vec::new(),
            unknowns: vec!["0".into(), "v(a)".into()],
            states: 0,
            branches: Branches::default(),
        };
        let mut d = Inner {
            first: 0,
            branch: 0,
        };
        b.place(&mut d);
        assert_eq!(
            b.unknowns,
            ["0", "v(a)", "v(x1.q1#base)", "v(x1.q1#emitter)", "i(x1.q1)"]
        );
        assert_eq!((d.first, d.branch), (2, 4));
    }
}
