//! Library components: `library/components/<id>.json` (kind
//! `ryueda.libcomp`), what a design places. Each ties a symbol to its
//! footprints, pin to pads, with the part's value, parameters, maker and
//! supplier part numbers. Prices, stock and lifecycle are never in Git.

use crate::error::{Code, Error};
use crate::fault::{Fault, Severity};
use crate::footprint::Footprint;
use crate::id::Id;
use crate::symbol::{PinType, Symbol, pointer_escape};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub use ryueda_parts::category::Category;
/// A supplier's part number: the part data's offer, one shape everywhere.
pub use ryueda_parts::record::Offer;

pub const KIND: &str = "ryueda.libcomp";
/// The newest format read: 2 holds `category` and `alternates`, 3 `sim`,
/// 4 `si`, 5 `pin_data` and `footprint_only` (ryueda 18.E), 7 `jumper`
/// (ryueda 16.E; 6 is ryueda 19.E's `maker_datasheet`); each written only
/// by files that have them ([`format_of`]).
pub const FORMAT: u64 = 8;

/// A jumper's fabricated state (ryueda 16.E).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JumperState {
    Open,
    Bridged,
}

impl JumperState {
    pub fn as_str(self) -> &'static str {
        match self {
            JumperState::Open => "open",
            JumperState::Bridged => "bridged",
        }
    }
}

/// How a jumper is made (ryueda 16.E).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JumperKind {
    Solder,
    Wire,
    Header,
}

/// A jumper library component: what it is, how it's made, and which pins a
/// bridge joins (for three-pad jumpers, the default pair) (ryueda 16.E).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Jumper {
    pub kind: JumperKind,
    pub default: JumperState,
    /// The pins a bridge joins, group by group; empty: every pin is one
    /// group.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Vec<String>>,
}

/// A built-in simulation model: its value is the component's (or a
/// `params` entry: `r`, `c`, `l`, `dc`), its nodes `+ -`, a diode's `A K`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Builtin {
    R,
    C,
    L,
    V,
    I,
    D,
}

impl Builtin {
    pub const ALL: [Builtin; 6] = [
        Builtin::R,
        Builtin::C,
        Builtin::L,
        Builtin::V,
        Builtin::I,
        Builtin::D,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Builtin::R => "r",
            Builtin::C => "c",
            Builtin::L => "l",
            Builtin::V => "v",
            Builtin::I => "i",
            Builtin::D => "d",
        }
    }

    pub fn parse(s: &str) -> Option<Builtin> {
        Builtin::ALL.into_iter().find(|b| b.as_str() == s)
    }

    /// Its node names in order.
    pub fn nodes(self) -> &'static [&'static str] {
        match self {
            Builtin::D => &["A", "K"],
            _ => &["+", "-"],
        }
    }
}

/// A model in a SPICE file of the component's own library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRef {
    /// A file in `library/spice/`, by its name.
    pub file: String,
    /// A subcircuit or `.model` card it defines (or includes).
    pub name: String,
}

/// How a component simulates (ryueda 12, design 1144): exactly one of a
/// built-in, a model, or excluded.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sim {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin: Option<Builtin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelRef>,
    /// Left out of simulation on purpose (a mounting hole, a fiducial).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclude: bool,
    /// Symbol pin numbers in the model's node order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
    /// The model's parameters, as written.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
}

/// Which side of a channel a Touchstone port faces (ryueda 12.D): `a`
/// away from the board's routed path (a connector's cable, the far side
/// of a part in line), `b` toward it, at its pin's pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    A,
    B,
}

/// One Touchstone port: the symbol pin it is at and the side it faces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiPort {
    pub pin: String,
    pub side: Side,
}

/// How a component sits in a channel (format 4, ryueda 12.D): a
/// Touchstone file in `library/touchstone/`, by its name, and each of its
/// ports in the file's order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Si {
    pub file: String,
    pub ports: Vec<SiPort>,
}

/// A library object a file names: in another library by its alias, or
/// (no `library`) in the library the file is in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<Id>,
    pub id: Id,
}

impl LibRef {
    pub fn local(id: Id) -> LibRef {
        LibRef { library: None, id }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibComp {
    pub symbol: LibRef,
    /// The reference designator's letters: `R`, `C`, `U`.
    pub prefix: String,
    /// As written: `100nF`, `4k7`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// A URL: the distributor's, as a part record (`--from lcsc:`) fills
    /// it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub datasheet: String,
    /// The maker's datasheet, a URL (format 6, ryueda 19.E): preferred to
    /// `datasheet` where both are given ([`LibComp::datasheet_url`]).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub maker_datasheet: String,
    /// Each a string as written, a quantity or not (`"50 V"`, `"X7R"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub manufacturer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mpn: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<Offer>,
    /// What kind of part it is (design 347); inferred from the prefix when
    /// left out (see [`LibComp::category`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    /// Other makers' parts it may be bought as, after the first choice
    /// (`manufacturer`, `mpn`, `offers`): an approved manufacturer list,
    /// in ryuplm's shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternates: Vec<Alternate>,
    /// The first is the default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub footprints: Vec<Use>,
    /// Its simulation model (format 3, ryueda 12.A).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sim: Option<Sim>,
    /// Its S-parameters in a channel (format 4, ryueda 12.D).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub si: Option<Si>,
    /// What kind of jumper it is, when it is one (format 7, ryueda 16.E).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jumper: Option<Jumper>,
    /// What its pins do with voltages, by pin number or name (format 5,
    /// ryueda 18.E): the correctness rules read it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pin_data: BTreeMap<String, PinData>,
    /// Placed for its copper alone, never bought (format 5, ryueda 18.E):
    /// Tag-Connect pads, test pads, fiducials. No BOM line, no sourcing
    /// finding, no decoupling or rating demand; its pads still count where
    /// copper does (a test point).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub footprint_only: bool,
    /// Assembly corrections overriding its footprint's, form by form
    /// (format 8, ryueda 23.F, #1608).
    #[serde(default, skip_serializing_if = "crate::footprint::Assembly::is_empty")]
    pub assembly: crate::footprint::Assembly,
}

/// What a pin does with voltages (ryueda 18.E): the supply pin whose
/// voltage sets its levels, the most it accepts, its thresholds, and a
/// role the pull rule reads. Voltages are written as text (`5.5 V`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinData {
    /// The supply pin (number or name) whose rail sets its levels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// The most it takes, when more than its domain's voltage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerant: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vih: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vil: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voh: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<PinRole>,
}

/// A pin's role: a reset, enable or boot pin for the pull rule
/// (`sch_pull_missing`); an analog, bypass or reference pin, which a
/// capacitor to a rail holds (`sch_input_floating`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinRole {
    Reset,
    Enable,
    Boot,
    Analog,
    Bypass,
    Reference,
}

impl PinRole {
    /// Whether a capacitor alone holds the pin (an analog pin's level).
    pub fn held_by_capacitor(self) -> bool {
        matches!(self, PinRole::Analog | PinRole::Bypass | PinRole::Reference)
    }
}

impl PinData {
    fn volts(t: &Option<String>) -> Option<f64> {
        t.as_deref()
            .and_then(|t| crate::si::channel::quantity(t, ryu_doc::units::Dim::VOLTAGE))
    }

    pub fn tolerant_v(&self) -> Option<f64> {
        Self::volts(&self.tolerant)
    }

    pub fn vih_v(&self) -> Option<f64> {
        Self::volts(&self.vih)
    }

    pub fn vil_v(&self) -> Option<f64> {
        Self::volts(&self.vil)
    }

    pub fn voh_v(&self) -> Option<f64> {
        Self::volts(&self.voh)
    }
}

/// The correctness rules' data's faults, each at its JSON pointer: a
/// `pin_data` voltage that doesn't read as one, a `decoupling` parameter
/// that doesn't read as a count of capacitors.
pub fn pin_data_faults(c: &LibComp) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (pin, d) in &c.pin_data {
        for (field, v) in [
            ("tolerant", &d.tolerant),
            ("vih", &d.vih),
            ("vil", &d.vil),
            ("voh", &d.voh),
        ] {
            if v.is_some() && PinData::volts(v).is_none() {
                out.push((
                    format!("/pin_data/{}/{field}", pointer_escape(pin)),
                    format!(
                        "{field} {:?} isn't a voltage (write it as 5.5 V)",
                        v.as_deref().unwrap_or("")
                    ),
                ));
            }
        }
    }
    if let Some(t) = c.parameters.get("decoupling")
        && crate::correct::rules::Spec::read(t).is_none()
    {
        out.push((
            "/parameters/decoupling".into(),
            format!("decoupling {t:?} isn't a count of capacitors (write it as 2x100nF+1x4.7uF)"),
        ));
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Alternate {
    pub manufacturer: String,
    pub mpn: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<crate::schema::foreign::Offer>")]
    pub offers: Vec<Offer>,
}

/// The format a component's file is written at: 8 with an assembly
/// correction, 7 with a jumper, 6 with
/// a maker's datasheet, 5 with pin data or footprint-only, 4 with
/// S-parameters, 3 with a simulation binding, else 2 with a category or
/// alternates, else 1, so every other file reads in older ryuedas.
pub fn format_of(c: &LibComp) -> u64 {
    if !c.assembly.is_empty() {
        8
    } else if c.jumper.is_some() {
        7
    } else if !c.maker_datasheet.is_empty() {
        6
    } else if !c.pin_data.is_empty() || c.footprint_only {
        5
    } else if c.si.is_some() {
        4
    } else if c.sim.is_some() {
        3
    } else if c.category.is_some() || !c.alternates.is_empty() {
        2
    } else {
        1
    }
}

/// A footprint the component may take, and which pads each symbol pin
/// connects to. A pin left out connects to the pad of its own number.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Use {
    pub footprint: LibRef,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, Vec<String>>,
}

impl Use {
    /// The pads symbol pin `pin` connects to: its list, else the pad of
    /// its own number.
    pub fn pads_of<'a>(&'a self, pin: &'a str) -> Vec<&'a str> {
        match self.pins.get(pin) {
            Some(pads) => pads.iter().map(String::as_str).collect(),
            None => vec![pin],
        }
    }
}

impl LibComp {
    /// The datasheet to read (ryueda 19.E): the maker's where given, else
    /// the distributor's, with which it is (`maker`, `distributor`);
    /// `None` when neither is.
    pub fn datasheet_url(&self) -> Option<(&str, &'static str)> {
        if !self.maker_datasheet.is_empty() {
            Some((&self.maker_datasheet, "maker"))
        } else if !self.datasheet.is_empty() {
            Some((&self.datasheet, "distributor"))
        } else {
            None
        }
    }

    /// Its category, and whether it was inferred from the prefix.
    pub fn category(&self) -> (Category, bool) {
        match self.category {
            Some(c) => (c, false),
            None => (Category::from_prefix(&self.prefix), true),
        }
    }

    /// What the part data's checks find from the file alone: a vocabulary
    /// parameter whose value doesn't read (`parameter_invalid`, a
    /// warning); an alternate without its maker or part number, or a part
    /// number named twice among the first choice and the alternates
    /// (errors).
    pub fn check_data(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        out.extend(self.assembly.faults("/assembly"));
        for (name, text) in &self.parameters {
            if let Some(Err(e)) = ryueda_parts::param::read(name, text) {
                out.push(Fault {
                    severity: Severity::Warning,
                    error: e.with("pointer", format!("/parameters/{}", pointer_escape(name))),
                });
            }
        }
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        if !self.mpn.is_empty() {
            seen.insert(&self.mpn);
        }
        for (i, a) in self.alternates.iter().enumerate() {
            if a.mpn.trim().is_empty() || a.manufacturer.trim().is_empty() {
                out.push(
                    Fault::error(
                        Code::InvalidDocument,
                        "an alternate names its maker and part number",
                    )
                    .with("pointer", format!("/alternates/{i}")),
                );
            } else if !seen.insert(&a.mpn) {
                out.push(
                    Fault::error(
                        Code::DuplicateId,
                        format!("{} is listed twice among the part numbers", a.mpn),
                    )
                    .with("pointer", format!("/alternates/{i}/mpn"))
                    .with("mpn", &a.mpn),
                );
            }
        }
        for (pointer, message) in pin_data_faults(self) {
            out.push(Fault::error(Code::ParameterInvalid, message).with("pointer", pointer));
        }
        out
    }

    /// What its `jumper` gets wrong (ryueda 16.E): a group naming a pin
    /// the symbol lacks, or a pin in two groups, is an `invalid_document`
    /// error; a jumper whose category isn't `jumper` is a
    /// `libcomp_jumper_not_jumper` warning.
    pub fn judge_jumper(&self, symbol: Option<&Symbol>) -> Vec<Fault> {
        let Some(j) = &self.jumper else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for (g, group) in j.groups.iter().enumerate() {
            for (i, pin) in group.iter().enumerate() {
                let pointer = format!("/jumper/groups/{g}/{i}");
                if symbol.is_some_and(|s| !s.pins.contains_key(pin)) {
                    out.push(
                        Fault::error(
                            Code::InvalidDocument,
                            format!(
                                "the jumper's group {g} names pin {pin}, which the symbol lacks"
                            ),
                        )
                        .with("pointer", pointer)
                        .with("pin", pin),
                    );
                } else if !seen.insert(pin) {
                    out.push(
                        Fault::error(
                            Code::InvalidDocument,
                            format!("pin {pin} is in two of the jumper's groups"),
                        )
                        .with("pointer", pointer)
                        .with("pin", pin),
                    );
                }
            }
        }
        let (category, _) = self.category();
        if category != Category::Jumper {
            out.push(
                Fault::warning(
                    Code::LibcompJumperNotJumper,
                    format!(
                        "it has a jumper, but its category is {}, not jumper",
                        category.as_str()
                    ),
                )
                .with("pointer", "/jumper")
                .with("category", category.as_str()),
            );
        }
        out
    }

    /// What the component's checks find, given its symbol and footprints
    /// as they resolve (an error for one that doesn't): every symbol pin
    /// on at least one pad of each footprint (`no_connect` pins excepted),
    /// no pad named by two pins, pin maps naming the symbol's pins and the
    /// footprint's pads, and (a warning) numbered pads no pin maps.
    pub fn check(
        &self,
        symbol: Result<&Symbol, Error>,
        footprints: &[Result<&Footprint, Error>],
    ) -> Vec<Fault> {
        let mut out = Vec::new();
        let unresolved = |e: Error, ptr: String| Fault {
            severity: crate::fault::Severity::Error,
            error: e.with("pointer", ptr),
        };
        let symbol = match symbol {
            Ok(s) => Some(s),
            Err(e) => {
                out.push(unresolved(e, "/symbol".into()));
                None
            }
        };
        if let Some(s) = symbol {
            let named = |k: &str| s.pins.contains_key(k) || s.pins.values().any(|p| p.name == k);
            for (k, d) in &self.pin_data {
                let ptr = format!("/pin_data/{}", pointer_escape(k));
                if !named(k) {
                    out.push(
                        Fault::error(
                            Code::ParameterInvalid,
                            format!("pin_data names pin {k}, which the symbol hasn't"),
                        )
                        .with("pointer", ptr.clone())
                        .with("pin", k),
                    );
                }
                if let Some(dm) = &d.domain
                    && !named(dm)
                {
                    out.push(
                        Fault::error(
                            Code::ParameterInvalid,
                            format!(
                                "pin_data's domain for {k} names pin {dm}, which the symbol hasn't"
                            ),
                        )
                        .with("pointer", format!("{ptr}/domain"))
                        .with("pin", dm),
                    );
                }
            }
        }
        for (i, (u, f)) in self.footprints.iter().zip(footprints).enumerate() {
            let ptr = format!("/footprints/{i}");
            let f = match f {
                Ok(f) => *f,
                Err(e) => {
                    out.push(unresolved(e.clone(), format!("{ptr}/footprint")));
                    continue;
                }
            };
            let Some(s) = symbol else { continue };
            for pin in u.pins.keys() {
                if !s.pins.contains_key(pin) {
                    out.push(
                        Fault::error(Code::PinNotFound, format!("the symbol has no pin {pin}"))
                            .with("pointer", format!("{ptr}/pins/{}", pointer_escape(pin)))
                            .with("pin", pin),
                    );
                }
            }
            let numbers = f.numbers();
            let mut taken: BTreeMap<&str, &str> = BTreeMap::new();
            for (n, p) in &s.pins {
                let pads = u.pads_of(n);
                let at = |what: &str| match u.pins.contains_key(n) {
                    true => format!("{ptr}/pins/{}{what}", pointer_escape(n)),
                    false => format!("{ptr}/pins"),
                };
                for pad in pads.iter().filter(|p| !numbers.contains(**p)) {
                    if u.pins.contains_key(n) {
                        out.push(
                            Fault::error(
                                Code::FootprintPadUnmapped,
                                format!("the footprint has no pad {pad} for pin {n}"),
                            )
                            .with("pointer", at(""))
                            .with("pin", n)
                            .with("pad", pad),
                        );
                    }
                }
                let on: Vec<&str> = pads.into_iter().filter(|p| numbers.contains(*p)).collect();
                if on.is_empty() && p.ty != PinType::NoConnect {
                    out.push(
                        Fault::error(
                            Code::PinWithoutPad,
                            format!("pin {n} connects to no pad of {}", u.footprint.id),
                        )
                        .with("pointer", at(""))
                        .with("pin", n),
                    );
                }
                for pad in on {
                    if let Some(other) = taken.insert(pad, n) {
                        out.push(
                            Fault::error(
                                Code::PadMappedTwice,
                                format!("pad {pad} is mapped by pins {other} and {n}"),
                            )
                            .with("pointer", at(""))
                            .with("pad", pad)
                            .with("pins", [other, n.as_str()]),
                        );
                    }
                }
            }
            let unmapped: BTreeSet<&str> = numbers
                .into_iter()
                .filter(|pad| !taken.contains_key(pad))
                .collect();
            for pad in unmapped {
                out.push(
                    Fault::warning(
                        Code::PadWithoutPin,
                        format!("pad {pad} of {} has no pin", u.footprint.id),
                    )
                    .with("pointer", format!("{ptr}/pins"))
                    .with("pad", pad),
                );
            }
        }
        out
    }
}

/// The members of a library component's file that don't change the part
/// (ryueda 23.F, #1616): what a format step, a catalogue or a later edit
/// adds. Every other member is the part's identity ([`identity`]).
pub const NOT_IDENTITY: [&str; 9] = [
    "format",
    "category",
    "description",
    "datasheet",
    "maker_datasheet",
    "offers",
    "alternates",
    // How a fabricator's service turns it, not what it is (#1608).
    "assembly",
    // Not a member of [`LibComp`]: the file's own.
    "kind",
];

/// The members of a library component that make the part (ryueda 23.F):
/// a test checks every field of [`LibComp`] is here or in
/// [`NOT_IDENTITY`].
pub const IDENTITY: [&str; 12] = [
    "symbol",
    "prefix",
    "value",
    "parameters",
    "manufacturer",
    "mpn",
    "footprints",
    "sim",
    "si",
    "jumper",
    "pin_data",
    "footprint_only",
];

/// A library component file's JSON with every [`NOT_IDENTITY`] member
/// taken out: two files of one part have equal identities.
pub fn identity(v: &serde_json::Value) -> serde_json::Value {
    let mut out = v.clone();
    if let Some(o) = out.as_object_mut() {
        for k in NOT_IDENTITY {
            o.remove(k);
        }
    }
    out
}

/// Which of two files of one part holds more ([`fuller`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fuller {
    /// Neither adds anything to the other.
    Same,
    Ours,
    Theirs,
}

/// Which side's file is the other's plus additions, where both are one
/// part (equal [`identity`]): every member the other has, it has with the
/// same value (`format` aside, a step neither side made the part with).
/// `None` for two parts, and for two sides that each add a member or
/// hold one member with different values: both changed it, a real
/// conflict (design 1509, 23.F).
pub fn fuller(ours: &serde_json::Value, theirs: &serde_json::Value) -> Option<Fuller> {
    if identity(ours) != identity(theirs) {
        return None;
    }
    let (o, t) = (ours.as_object()?, theirs.as_object()?);
    let (mut more_ours, mut more_theirs) = (false, false);
    for k in NOT_IDENTITY
        .iter()
        .filter(|k| **k != "format" && **k != "kind")
    {
        match (o.get(*k), t.get(*k)) {
            (Some(a), Some(b)) if a != b => return None,
            (Some(_), None) => more_ours = true,
            (None, Some(_)) => more_theirs = true,
            _ => {}
        }
    }
    match (more_ours, more_theirs) {
        (false, false) => Some(Fuller::Same),
        (true, false) => Some(Fuller::Ours),
        (false, true) => Some(Fuller::Theirs),
        (true, true) => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::doc;
    use crate::footprint::tests::r0402;
    use crate::symbol::tests::resistor;
    use serde_json::json;

    pub fn r_100k() -> LibComp {
        let v = json!({
            "kind": KIND, "format": 1,
            "symbol": {"id": "r"}, "prefix": "R", "value": "100k",
            "parameters": {"tolerance": "1%", "power": "62.5 mW"},
            "manufacturer": "Yageo", "mpn": "RC0402FR-07100KL",
            "offers": [{"supplier": "LCSC", "sku": "C25741"}],
            "footprints": [{"footprint": {"id": "r_0402_1005metric"}}]
        });
        doc::from_value(v, "library/components/r_100k.json", KIND, FORMAT).unwrap()
    }

    fn sj() -> LibComp {
        let mut c = r_100k();
        c.prefix = "JP".into();
        c.category = Some(Category::Jumper);
        c.jumper = Some(Jumper {
            kind: JumperKind::Solder,
            default: JumperState::Open,
            groups: vec![vec!["1".into(), "2".into()]],
        });
        c
    }

    /// ryueda 23.F: every field of a library component is either the
    /// part's identity or listed as not, and the list names only fields
    /// (or the file's own `kind` and `format`).
    #[test]
    fn identity_drops_only_the_members_that_dont_change_the_part() {
        let full = r_100k();
        let mut c = full.clone();
        c.description = "d".into();
        c.datasheet = "https://x".into();
        c.maker_datasheet = "https://y".into();
        c.category = Some(Category::Resistor);
        c.alternates = vec![Alternate {
            manufacturer: "m".into(),
            mpn: "p".into(),
            offers: Vec::new(),
        }];
        c.assembly.rotation_mdeg.insert("jlc".into(), 270_000);
        let v = doc::to_value(&c, KIND, format_of(&c));
        let fields: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        for k in NOT_IDENTITY {
            assert!(
                fields.iter().any(|f| f == k),
                "{k} isn't a member of a library component's file: {fields:?}"
            );
        }
        let id = identity(&v);
        for k in NOT_IDENTITY {
            assert!(id.get(k).is_none(), "{k} kept");
        }
        for k in [
            "symbol",
            "prefix",
            "value",
            "parameters",
            "manufacturer",
            "mpn",
            "footprints",
        ] {
            assert_eq!(id[k], v[k], "{k}");
        }
        assert_eq!(identity(&doc::to_value(&full, KIND, 1)), id);
        // Every field chooses a side: serde names them all when one is
        // unknown.
        let e = serde_json::from_value::<LibComp>(json!({"zz_unknown": 1}))
            .unwrap_err()
            .to_string();
        let listed = e
            .split("expected one of ")
            .nth(1)
            .expect("serde lists the fields");
        let names: Vec<&str> = listed
            .split(", ")
            .map(|f| {
                f.trim_matches(|c: char| c == '`' || c.is_whitespace() || c == ',')
                    .split('`')
                    .next()
                    .unwrap_or_default()
            })
            .filter(|f| !f.is_empty())
            .collect();
        assert!(names.len() >= 18, "{e}");
        for f in names {
            assert!(
                IDENTITY.contains(&f) || NOT_IDENTITY.contains(&f),
                "{f}: a new field of LibComp must be in IDENTITY or NOT_IDENTITY"
            );
        }
    }

    /// #1616's `r_100k`: theirs adds `category` and steps `format`, so it
    /// is the fuller; two sides each adding, or holding one member with
    /// different values, aren't.
    #[test]
    fn fuller_names_the_side_with_additions_and_refuses_two_changes() {
        let ours = doc::to_value(&r_100k(), KIND, 1);
        let mut theirs = ours.clone();
        theirs["category"] = json!("resistor");
        theirs["format"] = json!(5);
        assert_eq!(fuller(&ours, &theirs), Some(Fuller::Theirs));
        assert_eq!(fuller(&theirs, &ours), Some(Fuller::Ours));
        assert_eq!(fuller(&ours, &ours), Some(Fuller::Same));
        let mut described = ours.clone();
        described["description"] = json!("a resistor");
        let mut offered = ours.clone();
        offered["offers"] = json!([{"supplier": "LCSC", "sku": "C1"}]);
        offered.as_object_mut().unwrap().remove("description");
        let mut no_offers = described.clone();
        no_offers.as_object_mut().unwrap().remove("offers");
        assert_eq!(fuller(&no_offers, &offered), None, "each side adds one");
        assert_eq!(fuller(&ours, &offered), None, "one member, two values");
        let mut valued = ours.clone();
        valued["value"] = json!("10k");
        assert_eq!(fuller(&ours, &valued), None, "two parts");
    }

    #[test]
    fn a_jumper_libcomp_round_trips_at_format_7() {
        let c = sj();
        assert_eq!(format_of(&c), 7);
        let v = doc::to_value(&c, KIND, format_of(&c));
        assert_eq!(v["format"], 7);
        assert_eq!(
            v["jumper"],
            json!({"kind": "solder", "default": "open", "groups": [["1", "2"]]})
        );
        let back: LibComp = doc::from_value(v, "library/components/sj.json", KIND, FORMAT).unwrap();
        assert_eq!(back, c);
        let mut none = c.clone();
        none.jumper = None;
        assert_eq!(format_of(&none), 2, "without a jumper it drops back");
    }

    #[test]
    fn a_jumper_groups_pins_must_be_its_symbols() {
        let s = resistor();
        let mut c = sj();
        assert!(
            c.judge_jumper(Some(&s)).is_empty(),
            "{:?}",
            c.judge_jumper(Some(&s))
        );
        c.jumper.as_mut().unwrap().groups = vec![vec!["1".into(), "3".into()]];
        let f = c.judge_jumper(Some(&s));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].error.code, Code::InvalidDocument);
        assert_eq!(f[0].severity, Severity::Error);
        assert_eq!(f[0].error.details["pointer"], "/jumper/groups/0/1");
        c.jumper.as_mut().unwrap().groups = vec![vec!["1".into()], vec!["1".into(), "2".into()]];
        let f = c.judge_jumper(Some(&s));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].error.details["pointer"], "/jumper/groups/1/0");
        // A jumper that isn't categorised one is a warning.
        let mut c = sj();
        c.category = Some(Category::Resistor);
        let f = c.judge_jumper(Some(&s));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].error.code, Code::LibcompJumperNotJumper);
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].error.details["category"], "resistor");
    }

    #[test]
    fn a_makers_datasheet_is_format_6_and_preferred() {
        let mut c = r_100k();
        assert_eq!(c.datasheet_url(), None);
        c.datasheet = "https://lcsc.example/C25741.pdf".into();
        assert_eq!(
            c.datasheet_url(),
            Some(("https://lcsc.example/C25741.pdf", "distributor"))
        );
        assert_eq!(format_of(&c), 1, "a distributor's alone keeps format 1");
        c.maker_datasheet = "https://yageo.example/rc.pdf".into();
        assert_eq!(
            c.datasheet_url(),
            Some(("https://yageo.example/rc.pdf", "maker"))
        );
        assert_eq!(format_of(&c), 6);
        let text = doc::to_string(&c, KIND, format_of(&c));
        assert!(
            text.contains(r#""maker_datasheet": "https://yageo.example/rc.pdf""#),
            "{text}"
        );
        assert_eq!(
            doc::read::<LibComp>(text.as_bytes(), "c.json", KIND, FORMAT).unwrap(),
            c
        );
    }

    #[test]
    fn pin_data_reads_checks_and_needs_format_5() {
        let v = json!({
            "kind": KIND, "format": 5, "symbol": {"id": "mcu"}, "prefix": "U",
            "pin_data": {"PA9": {"domain": "VDDIO", "tolerant": "5.5 V"}, "NRST": {"role": "reset"}}
        });
        let c: LibComp = doc::from_value(v, "library/components/c.json", KIND, FORMAT).unwrap();
        assert_eq!(c.pin_data["PA9"].domain.as_deref(), Some("VDDIO"));
        assert_eq!(c.pin_data["PA9"].tolerant_v(), Some(5.5));
        assert_eq!(c.pin_data["NRST"].role, Some(PinRole::Reset));
        assert_eq!(format_of(&c), 5);
        let mut plain = c.clone();
        plain.pin_data.clear();
        assert_eq!(
            format_of(&plain),
            1,
            "a file without pin data keeps its older format"
        );
        // A tolerance that isn't a voltage is a fault at its pointer.
        let mut bad = c.clone();
        bad.pin_data.get_mut("PA9").unwrap().tolerant = Some("fast".into());
        let faults = pin_data_faults(&bad);
        assert_eq!(faults[0].0, "/pin_data/PA9/tolerant");
        let checked = bad.check_data();
        assert!(
            checked
                .iter()
                .any(|f| f.error.code == Code::ParameterInvalid
                    && f.error.details["pointer"] == "/pin_data/PA9/tolerant"),
            "{checked:?}"
        );
    }

    #[test]
    fn format_2_holds_categories_and_alternates() {
        let mut c = r_100k();
        assert_eq!(format_of(&c), 1);
        assert_eq!(c.category(), (Category::Resistor, true));
        c.category = Some(Category::Other);
        c.alternates.push(Alternate {
            manufacturer: "Vishay".into(),
            mpn: "CRCW0402100KFKED".into(),
            offers: vec![Offer {
                supplier: "Mouser".into(),
                sku: "71-CRCW0402100KFKED".into(),
            }],
        });
        assert_eq!(format_of(&c), 2);
        let text = doc::to_string(&c, KIND, format_of(&c));
        assert!(text.contains("\"format\": 2"), "{text}");
        assert_eq!(
            doc::read::<LibComp>(text.as_bytes(), "c.json", KIND, FORMAT).unwrap(),
            c
        );
        assert_eq!(c.category(), (Category::Other, false));
        let e = doc::read::<LibComp>(text.as_bytes(), "c.json", KIND, 1).unwrap_err();
        assert_eq!(e.code, Code::FormatTooNew);
        let bad = text.replace("\"other\"", "\"valve\"");
        assert_eq!(
            doc::read::<LibComp>(bad.as_bytes(), "c.json", KIND, FORMAT)
                .unwrap_err()
                .code,
            Code::InvalidDocument
        );
    }

    #[test]
    fn format_3_holds_a_simulation_binding() {
        let mut c = r_100k();
        c.sim = Some(Sim {
            builtin: Some(Builtin::R),
            pins: vec!["1".into(), "2".into()],
            ..Sim::default()
        });
        assert_eq!(format_of(&c), 3);
        let text = doc::to_string(&c, KIND, format_of(&c));
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["sim"], json!({"builtin": "r", "pins": ["1", "2"]}));
        assert_eq!(v["format"], 3);
        assert_eq!(
            doc::read::<LibComp>(text.as_bytes(), "c.json", KIND, FORMAT).unwrap(),
            c
        );
        assert_eq!(
            doc::read::<LibComp>(text.as_bytes(), "c.json", KIND, 2)
                .unwrap_err()
                .code,
            Code::FormatTooNew
        );
        // Without one, a file keeps the format it had.
        c.sim = None;
        assert_eq!(format_of(&c), 1);
        let bad = text.replace("\"pins\"", "\"legs\"");
        assert_eq!(
            doc::read::<LibComp>(bad.as_bytes(), "c.json", KIND, FORMAT)
                .unwrap_err()
                .code,
            Code::InvalidDocument
        );
        let model: Sim = serde_json::from_value(json!({
            "model": {"file": "opamp.lib", "name": "RYU_OPAMP"},
            "pins": ["3", "2", "7", "4", "6"],
            "params": {"gain": "1e5"}
        }))
        .unwrap();
        assert_eq!(model.model.as_ref().unwrap().name, "RYU_OPAMP");
        let off: Sim = serde_json::from_value(json!({"exclude": true})).unwrap();
        assert!(off.exclude);
        assert_eq!(
            serde_json::to_value(&off).unwrap(),
            json!({"exclude": true})
        );
    }

    #[test]
    fn format_4_holds_s_parameters() {
        let mut c = r_100k();
        c.si = Some(Si {
            file: "r.s2p".into(),
            ports: vec![
                SiPort {
                    pin: "1".into(),
                    side: Side::A,
                },
                SiPort {
                    pin: "2".into(),
                    side: Side::B,
                },
            ],
        });
        assert_eq!(format_of(&c), 4);
        let text = doc::to_string(&c, KIND, format_of(&c));
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            v["si"],
            json!({"file": "r.s2p", "ports": [{"pin": "1", "side": "a"}, {"pin": "2", "side": "b"}]})
        );
        assert_eq!(
            doc::read::<LibComp>(text.as_bytes(), "c.json", KIND, FORMAT).unwrap(),
            c
        );
        assert_eq!(
            doc::read::<LibComp>(text.as_bytes(), "c.json", KIND, 3)
                .unwrap_err()
                .code,
            Code::FormatTooNew
        );
        let bad = text.replace("\"b\"", "\"c\"");
        assert_eq!(
            doc::read::<LibComp>(bad.as_bytes(), "c.json", KIND, FORMAT)
                .unwrap_err()
                .code,
            Code::InvalidDocument
        );
    }

    #[test]
    fn data_checks_find_unreadable_parameters_and_doubled_alternates() {
        let mut c = r_100k();
        assert!(c.check_data().is_empty());
        c.parameters.insert("capacitance".into(), "lots".into());
        c.parameters.insert("colour".into(), "beige".into());
        c.alternates.push(Alternate {
            manufacturer: "Yageo".into(),
            mpn: c.mpn.clone(),
            offers: vec![],
        });
        c.alternates.push(Alternate {
            manufacturer: String::new(),
            mpn: "X".into(),
            offers: vec![],
        });
        let found: Vec<(Code, bool, String)> = c
            .check_data()
            .into_iter()
            .map(|f| {
                (
                    f.error.code,
                    f.is_error(),
                    f.error.details["pointer"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (
                    Code::ParameterInvalid,
                    false,
                    "/parameters/capacitance".to_owned()
                ),
                (Code::DuplicateId, true, "/alternates/0/mpn".to_owned()),
                (Code::InvalidDocument, true, "/alternates/1".to_owned()),
            ]
        );
    }

    fn codes(c: &LibComp, s: &Symbol, f: &Footprint) -> Vec<(Code, String)> {
        c.check(Ok(s), &[Ok(f)])
            .into_iter()
            .map(|x| {
                (
                    x.error.code,
                    x.error.details["pointer"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    #[test]
    fn components_read_write_and_map_by_identity() {
        let c = r_100k();
        let text = doc::to_string(&c, KIND, FORMAT);
        assert_eq!(
            doc::read::<LibComp>(text.as_bytes(), "c.json", KIND, FORMAT).unwrap(),
            c
        );
        assert!(!text.contains("\"library\""));
        assert!(!text.contains("\"pins\""));
        assert!(codes(&c, &resistor(), &r0402()).is_empty());
    }

    /// #1573: an NPTH hole with an empty number has no pin to want; an
    /// unnumbered SMD pad, or a numbered NPTH pad, still does.
    #[test]
    fn an_unnumbered_npth_hole_wants_no_pin() {
        let hole = |number: &str, kind: &str| -> crate::footprint::Pad {
            serde_json::from_value(json!({
                "number": number, "kind": kind, "shape": {"type": "circle"},
                "at": [0, 1_000_000], "size": [990_000, 990_000],
                "drill": {"shape": "round", "diameter_nm": 990_000},
                "layers": ["mask.top", "mask.bottom"]
            }))
            .unwrap()
        };
        let with = |p: crate::footprint::Pad| {
            let mut f = r0402();
            f.pads.insert(Id::parse("h1", "pad").unwrap(), p);
            codes(&r_100k(), &resistor(), &f)
        };
        assert!(with(hole("", "npth")).is_empty());
        assert_eq!(
            with(hole("3", "npth")),
            [(Code::PadWithoutPin, "/footprints/0/pins".to_owned())]
        );
        assert_eq!(
            with(hole("", "smd")),
            [(Code::PadWithoutPin, "/footprints/0/pins".to_owned())]
        );
    }

    #[test]
    fn checks_find_pins_without_pads_and_pads_mapped_twice() {
        let (s, f) = (resistor(), r0402());
        let mut c = r_100k();
        c.footprints[0].pins = [
            ("1".to_owned(), vec!["1".to_owned(), "2".to_owned()]),
            ("3".to_owned(), vec!["1".to_owned()]),
        ]
        .into();
        assert_eq!(
            codes(&c, &s, &f),
            vec![
                (Code::PinNotFound, "/footprints/0/pins/3".to_owned()),
                (Code::PadMappedTwice, "/footprints/0/pins".to_owned()),
            ]
        );
        c.footprints[0].pins = [("2".to_owned(), vec!["9".to_owned()])].into();
        assert_eq!(
            codes(&c, &s, &f),
            vec![
                (
                    Code::FootprintPadUnmapped,
                    "/footprints/0/pins/2".to_owned()
                ),
                (Code::PinWithoutPad, "/footprints/0/pins/2".to_owned()),
                (Code::PadWithoutPin, "/footprints/0/pins".to_owned()),
            ]
        );
        // Its details are the ones its code declares (Q1352).
        let unmapped = c.check(Ok(&s), &[Ok(&f)]);
        assert_eq!(unmapped[0].error.details["pad"], "9");
        assert_eq!(unmapped[0].error.details["pin"], "2");
        let warn = c.check(Ok(&s), &[Ok(&f)]);
        assert!(!warn.last().unwrap().is_error());
        // A pin that connects to nothing by design needs no pad.
        let mut s = s;
        s.pins.get_mut("2").unwrap().ty = PinType::NoConnect;
        c.footprints[0].pins.clear();
        c.footprints[0].pins.insert("2".into(), vec![]);
        assert_eq!(
            codes(&c, &s, &f),
            vec![(Code::PadWithoutPin, "/footprints/0/pins".to_owned())]
        );
    }

    #[test]
    fn what_doesnt_resolve_is_a_fault_where_it_is_named() {
        let c = r_100k();
        let gone = || Error::new(Code::NotFound, "no such symbol");
        let found = c.check(
            Err(gone()),
            &[Err(Error::new(Code::LibraryMissing, "no library"))],
        );
        let at: Vec<(Code, &str)> = found
            .iter()
            .map(|x| (x.error.code, x.error.details["pointer"].as_str().unwrap()))
            .collect();
        assert_eq!(
            at,
            [
                (Code::NotFound, "/symbol"),
                (Code::LibraryMissing, "/footprints/0/footprint")
            ]
        );
    }
}
