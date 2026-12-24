//! A design as the review checks read it (ryueda 12.F): each placed
//! component's category, value and parameters (its own over its library
//! component's), each net's rail voltage and whether it is ground, and
//! which pins are on each net.

use crate::netlist::Netlist;
use crate::project::Project;
use ryu_doc::units::Dim;
use ryueda_parts::category::Category;
use std::collections::BTreeMap;

/// A placed component.
pub struct Comp {
    pub refdes: String,
    pub category: Option<Category>,
    pub value: Option<String>,
    pub params: BTreeMap<String, String>,
    pub tags: Vec<String>,
    pub dnp: bool,
}

/// A flattened net.
pub struct Net {
    pub name: String,
    /// The rail's voltage, for a rail that has one.
    pub volts: Option<f64>,
    pub rail: bool,
    pub ground: bool,
}

/// A design's components and nets, by the netlist's indices.
pub struct Model<'a> {
    pub nl: &'a Netlist,
    pub comps: Vec<Comp>,
    pub nets: Vec<Net>,
    /// Each net's pins: (component, pin) indices.
    pub on: Vec<Vec<(usize, usize)>>,
    /// Each net's representative in the group bridged jumpers tie it
    /// into ([`Netlist::tied`], ryueda 16.E).
    pub tie_of: Vec<usize>,
    /// The tied groups by representative ([`Netlist::tie_groups`]).
    pub groups: std::sync::OnceLock<std::collections::BTreeMap<usize, Vec<usize>>>,
    /// `0..nets`, so an untied net's group is a slice of itself.
    pub index: Vec<usize>,
    /// The board `near` requirements measure on, when review was given
    /// one (ryueda 22.F).
    pub board: Option<&'a super::near::BoardView>,
}

/// A name normalised for matching: letters and digits, upper case
/// (`~{RESET}` and `nReset` both read `RESET`/`NRESET`).
pub fn norm(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// A pattern normalised as [`norm`] normalises the names it matches: its
/// glob characters (`*` any run, `#` digits) kept, so `*VDD` still
/// matches `IOVDD`.
pub fn norm_pattern(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '*' | '#'))
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// A name's words: split at anything not a letter or digit, upper case.
pub fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_uppercase)
        .collect()
}

impl<'a> Model<'a> {
    pub fn new(p: &Project, nl: &'a Netlist) -> Model<'a> {
        let comps = nl
            .occurrences
            .iter()
            .map(|o| {
                let lc = crate::erc::placed_libcomp(p, &o.of).and_then(|l| l.item.as_ref().ok());
                let comp = p
                    .conn
                    .blocks
                    .get(&o.block)
                    .and_then(|b| b.components.get(&o.component))
                    .and_then(|c| c.item.as_ref().ok());
                let mut params = lc.map(|l| l.parameters.clone()).unwrap_or_default();
                if let Some(c) = comp {
                    params.extend(c.parameters.iter().map(|(k, v)| (k.clone(), v.clone())));
                }
                Comp {
                    refdes: o.refdes.clone().unwrap_or_else(|| o.reference.clone()),
                    category: lc.map(|l| l.category().0),
                    value: o.value.clone(),
                    params,
                    tags: comp
                        .map(|c| c.tags.iter().cloned().collect())
                        .unwrap_or_default(),
                    dnp: crate::conn::dnp(p, o),
                }
            })
            .collect();
        let nets = nl
            .nets
            .iter()
            .map(|n| {
                let rail = n
                    .rail
                    .as_ref()
                    .and_then(|r| p.conn.rails.get(r))
                    .and_then(|r| r.item.as_ref().ok());
                let volts = rail
                    .and_then(|r| r.voltage.as_deref())
                    .and_then(|t| crate::si::channel::quantity(t, Dim::VOLTAGE));
                let named = rail.map_or(n.name.as_str(), |r| r.name.as_str());
                Net {
                    name: n.name.clone(),
                    volts,
                    rail: rail.is_some(),
                    ground: rail.is_some() && crate::board::pi::is_ground(named, volts),
                }
            })
            .collect();
        let mut on = vec![Vec::new(); nl.nets.len()];
        for (c, o) in nl.occurrences.iter().enumerate() {
            for (i, pin) in o.pins.iter().enumerate() {
                if let Some(n) = pin.net {
                    on[n].push((c, i));
                }
            }
        }
        Model {
            nl,
            comps,
            nets,
            on,
            tie_of: nl.tied(),
            groups: Default::default(),
            index: (0..nl.nets.len()).collect(),
            board: None,
        }
    }

    /// The nets tied into one with `n` by bridged jumpers, `n` among them
    /// (ryueda 16.E).
    pub fn group(&self, n: usize) -> impl Iterator<Item = usize> + '_ {
        // Most designs tie nothing: no scan of every net per call (#1976
        // review); a tied net's group is gathered once.
        let groups = self
            .groups
            .get_or_init(|| crate::netlist::Netlist::tie_groups(&self.tie_of));
        let g: &[usize] = match groups.get(&self.tie_of[n]) {
            Some(g) => g,
            None => std::slice::from_ref(&self.index[n]),
        };
        g.iter().copied()
    }

    /// A pin's reference (`mitayi/u3/26`), as ERC's findings name pins.
    pub fn pin_ref(&self, c: usize, i: usize) -> String {
        self.nl.pin_ref(c, i)
    }

    /// A component's reference (`mitayi/u3`).
    pub fn comp_ref(&self, c: usize) -> String {
        self.nl.occurrences[c].reference.clone()
    }

    /// A pin as people name it: `U3/26`.
    pub fn pin_label(&self, c: usize, i: usize) -> String {
        format!(
            "{}/{}",
            self.comps[c].refdes, self.nl.occurrences[c].pins[i].number
        )
    }

    /// A pin's name, normalised (`RUN`), or its number's.
    pub fn pin_name(&self, c: usize, i: usize) -> String {
        let p = &self.nl.occurrences[c].pins[i];
        norm(p.name.as_deref().unwrap_or(&p.number))
    }

    /// The nets a two-terminal part joins, when it has two pins on nets.
    pub fn ends(&self, c: usize) -> Option<(usize, usize)> {
        let pins = &self.nl.occurrences[c].pins;
        match pins.as_slice() {
            [a, b] => Some((a.net?, b.net?)),
            _ => None,
        }
    }

    /// Parts of `cat` placed (not DNP) with one end on `net`, and the net
    /// at their other end.
    pub fn across(&self, net: usize, cat: Category) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = self.on[net]
            .iter()
            .filter(|(c, _)| self.comps[*c].category == Some(cat) && !self.comps[*c].dnp)
            .filter_map(|(c, _)| {
                let (a, b) = self.ends(*c)?;
                let other = if a == net { b } else { a };
                (other != net || a == b).then_some((*c, other))
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// A component's value in `dim`: its value, else the vocabulary's
    /// parameter for it (`resistance`, `capacitance`).
    pub fn quantity(&self, c: usize, dim: Dim, param: &str) -> Option<f64> {
        let comp = &self.comps[c];
        comp.value
            .as_deref()
            .and_then(|v| crate::si::channel::quantity(v, dim))
            .or_else(|| {
                comp.params
                    .get(param)
                    .and_then(|v| crate::si::channel::quantity(v, dim))
            })
    }

    /// A parameter of the vocabulary as a number in `dim`.
    pub fn param(&self, c: usize, name: &str, dim: Dim) -> Option<f64> {
        self.comps[c]
            .params
            .get(name)
            .and_then(|v| crate::si::channel::quantity(v, dim))
    }

    /// Whether net `n` is a rail with a voltage above zero.
    pub fn supply(&self, n: usize) -> bool {
        !self.nets[n].ground && self.nets[n].volts.is_some_and(|v| v > 0.0)
    }
}
