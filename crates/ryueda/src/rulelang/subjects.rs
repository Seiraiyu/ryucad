//! What a block's rules may select (ryueda 18.D): its components, their
//! pins, its nets, rails, ports, labels, buses and harnesses, the layout's
//! regions and sheets, each with what is known of it, from the block's
//! input, its layout and the design's flattened netlist.

use super::cmp::Attr;
use crate::design::BlockFiles;
use crate::netlist::Netlist;
use crate::project::{Project, SELF};
use crate::query::{Attrs, Kind, Subject};
use crate::schem::{Laid, Of};
use ryu_doc::units::Dim;
use ryusch::input::{NetKind, PartKind};
use std::collections::{BTreeMap, BTreeSet};

/// One thing a rule may select, with what is known of it.
#[derive(Clone, Debug, Default)]
pub struct Item {
    pub kind: Option<Kind>,
    /// Its key in the block, the reference findings carry: a component's
    /// ID (`u3`), a pin's `<component>/<number>` (`u3/49`), a net's key
    /// as the layout has it (`qspi_ss`, `rail:gnd`, `port:sda`), and
    /// `label:<net key>`, `bus:<id>`, `harness:<id>`, `region:<id>`,
    /// `sheet:<id>`.
    pub key: String,
    /// What people call it: a designator, a pin as `U3/49`, a net's,
    /// region's or sheet's name.
    pub name: String,
    /// A component's library component (`alias/id`); a pin's, its
    /// component's.
    pub libcomp: Option<String>,
    pub category: Option<String>,
    pub tags: BTreeSet<String>,
    pub params: BTreeMap<String, String>,
    pub value: Option<String>,
    pub pin_name: Option<String>,
    pub pin_type: Option<String>,
    pub idiom: Vec<String>,
    pub dnp: Option<bool>,
    /// The title of the region it's drawn in.
    pub region: Option<String>,
    /// The sheet it's drawn on, by ID.
    pub sheet: Option<String>,
    /// The net's name, for a pin, net, rail, port or label.
    pub net: Option<String>,
    pub class: Option<String>,
    pub attrs: Attrs,
    /// Its parts in the layout's input (a component's units, a port's
    /// flag), by index.
    pub parts: Vec<usize>,
    /// Its net in the layout's input, by index.
    pub input_net: Option<usize>,
    /// A component's occurrences in the flattened netlist.
    pub occurrences: Vec<usize>,
    /// A pin's occurrences: (occurrence, pin) indices.
    pub occ_pins: Vec<(usize, usize)>,
    /// A net's flattened nets.
    pub flat_nets: Vec<usize>,
}

impl Item {
    /// What the query reads of it.
    pub fn subject(&self) -> Subject<'_> {
        let kind = self.kind;
        let is = |k: &[Kind]| kind.is_some_and(|x| k.contains(&x));
        let netted = is(&[Kind::Pin, Kind::Net, Kind::Rail, Kind::Port, Kind::Label]);
        Subject {
            kind,
            net: if netted { self.net.as_deref() } else { None },
            class: self.class.as_deref(),
            part: is(&[Kind::Component]).then_some(self.name.as_str()),
            value: self.value.as_deref(),
            tags: is(&[Kind::Component, Kind::Net, Kind::Rail]).then_some(&self.tags),
            params: is(&[Kind::Component]).then_some(&self.params),
            category: self.category.as_deref(),
            libcomp: self.libcomp.as_deref(),
            name: Some(self.name.as_str()),
            pin_name: self.pin_name.as_deref(),
            pin_type: self.pin_type.as_deref(),
            idiom: is(&[Kind::Component, Kind::Pin]).then_some(self.idiom.as_slice()),
            dnp: self.dnp,
            region: self.region.as_deref(),
            attrs: Some(&self.attrs),
            ..Subject::default()
        }
    }
}

/// A block's items, in a fixed order: components, their pins, nets,
/// rails, ports, labels and buses, harnesses, regions, then sheets.
pub struct Subjects<'a> {
    pub items: Vec<Item>,
    pub laid: &'a Laid,
    pub nl: &'a Netlist,
}

fn word<T: serde::Serialize>(v: &T) -> Option<String> {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
}

/// A pin's electrical type as files write it.
fn pin_type(k: ryusch::input::PinKind) -> &'static str {
    use ryusch::input::PinKind as K;
    match k {
        K::Input => "input",
        K::Output => "output",
        K::Bidirectional => "bidirectional",
        K::TriState => "tri_state",
        K::Passive => "passive",
        K::Free => "free",
        K::Unspecified => "unspecified",
        K::PowerIn => "power_in",
        K::PowerOut => "power_out",
        K::OpenCollector => "open_collector",
        K::OpenEmitter => "open_emitter",
        K::NoConnect => "no_connect",
    }
}

fn quantity(text: Option<&str>, dim: Dim) -> Option<Attr> {
    let v = crate::si::channel::quantity(text?, dim)?;
    Some(Attr::Quantity(v, dim))
}

impl<'a> Subjects<'a> {
    pub fn of(p: &Project, b: &BlockFiles, laid: &'a Laid, nl: &'a Netlist) -> Subjects<'a> {
        let input = &laid.built.input;
        let layout = &laid.outcome.layout;
        // Each part's region title and sheet, by part key.
        let mut region_of: BTreeMap<&str, &str> = BTreeMap::new();
        for r in layout.regions.values() {
            for k in &r.parts {
                region_of.insert(k.as_str(), r.title.as_str());
            }
        }
        // Each part's idioms, by input index.
        let mut idioms: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for i in &laid.outcome.idioms {
            let Some(k) = word(&i.kind) else { continue };
            for part in &i.parts {
                idioms.entry(*part).or_default().push(k.clone());
            }
            if let Some((part, _)) = i.anchor {
                idioms.entry(part).or_default().push(k.clone());
            }
        }
        for v in idioms.values_mut() {
            v.sort();
            v.dedup();
        }
        let mut items = Vec::new();
        let mut pins = Vec::new();
        // Components, by ID, with their units' parts.
        let mut units: BTreeMap<&crate::id::Id, Vec<usize>> = BTreeMap::new();
        for (i, of) in laid.built.of.iter().enumerate() {
            if let Of::Unit { component, .. } = of {
                units.entry(component).or_default().push(i);
            }
        }
        for (id, parts) in &units {
            let comp = b.components.get(*id).and_then(|c| c.item.as_ref().ok());
            let lc = comp.and_then(|c| {
                p.home(&c.of)
                    .ok()
                    .and_then(|l| l.components.get(&c.of.id))
                    .and_then(|l| l.item.as_ref().ok())
            });
            let category = lc.map(|l| l.category().0);
            let first = &input.parts[parts[0]];
            let occurrences: Vec<usize> = nl
                .occurrences
                .iter()
                .enumerate()
                .filter(|(_, o)| o.block == b.id && &o.component == *id)
                .map(|(i, _)| i)
                .collect();
            let mut params = lc.map(|l| l.parameters.clone()).unwrap_or_default();
            let mut tags = BTreeSet::new();
            if let Some(c) = comp {
                params.extend(c.parameters.iter().map(|(k, v)| (k.clone(), v.clone())));
                tags.extend(c.tags.iter().cloned());
            }
            let dnp = tags.contains("dnp")
                || occurrences
                    .first()
                    .is_some_and(|o| crate::erc::occurrence_dnp(p, &nl.occurrences[*o]));
            let value = comp
                .and_then(|c| c.value.clone())
                .or_else(|| (!first.value.is_empty()).then(|| first.value.clone()));
            let mut attrs = BTreeMap::new();
            let numbers: BTreeSet<&str> = parts
                .iter()
                .flat_map(|i| input.parts[*i].pins.iter().map(|p| p.number.as_str()))
                .collect();
            attrs.insert("pins".to_owned(), Attr::Count(numbers.len() as i64));
            if let Some(d) = crate::dreview::checklist::value_dim(category)
                && let Some(a) = quantity(value.as_deref(), d)
            {
                attrs.insert("value".to_owned(), a);
            }
            for (k, v) in &params {
                if let Some(d) = crate::dreview::checklist::param_dim(k)
                    && let Some(a) = quantity(Some(v), d)
                {
                    attrs.insert(k.clone(), a);
                }
            }
            let name = comp
                .and_then(|c| c.refdes.clone())
                .unwrap_or_else(|| id.to_string());
            let key0 = first.key.as_str();
            let idiom: Vec<String> = parts
                .iter()
                .flat_map(|i| idioms.get(i).cloned().unwrap_or_default())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let item = Item {
                kind: Some(Kind::Component),
                key: id.to_string(),
                name: name.clone(),
                libcomp: comp.map(|c| {
                    format!(
                        "{}/{}",
                        c.of.library.as_ref().map_or(SELF, |a| a.as_str()),
                        c.of.id
                    )
                }),
                category: category.map(|c| c.as_str().to_owned()),
                tags,
                params,
                value,
                idiom: idiom.clone(),
                dnp: Some(dnp),
                region: region_of.get(key0).map(|s| (*s).to_owned()),
                sheet: layout.placed.get(key0).map(|pl| pl.sheet.clone()),
                attrs: Attrs(attrs),
                parts: parts.clone(),
                occurrences: occurrences.clone(),
                ..Item::default()
            };
            // Its pins, by number, each once (a pin on several units is
            // the first unit's).
            let mut seen = BTreeSet::new();
            for i in parts {
                let part = &input.parts[*i];
                for pin in &part.pins {
                    if !seen.insert(pin.number.clone()) {
                        continue;
                    }
                    let occ_pins = occurrences
                        .iter()
                        .filter_map(|o| {
                            nl.occurrences[*o]
                                .pins
                                .iter()
                                .position(|x| x.number == pin.number)
                                .map(|x| (*o, x))
                        })
                        .collect();
                    pins.push(Item {
                        kind: Some(Kind::Pin),
                        key: format!("{id}/{}", pin.number),
                        name: format!("{name}/{}", pin.number),
                        libcomp: item.libcomp.clone(),
                        pin_name: Some(if pin.name.is_empty() {
                            pin.number.clone()
                        } else {
                            pin.name.clone()
                        }),
                        pin_type: Some(pin_type(pin.kind).to_owned()),
                        idiom: idioms.get(i).cloned().unwrap_or_default(),
                        net: pin.net.map(|n| input.nets[n].name.clone()),
                        input_net: pin.net,
                        region: item.region.clone(),
                        sheet: layout.placed.get(&part.key).map(|pl| pl.sheet.clone()),
                        parts: vec![*i],
                        occ_pins,
                        ..Item::default()
                    });
                }
            }
            items.push(item);
        }
        // Each input net's flattened nets, through the pins on it.
        let mut flat: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for pin in &pins {
            if let Some(n) = pin.input_net {
                for (o, i) in &pin.occ_pins {
                    if let Some(f) = nl.occurrences[*o].pins[*i].net {
                        flat.entry(n).or_default().insert(f);
                    }
                }
            }
        }
        for pin in &mut pins {
            if let Some(n) = pin.input_net
                && let Some(f) = flat.get(&n)
            {
                pin.class = nl.nets[*f.iter().next().unwrap()]
                    .class
                    .as_ref()
                    .map(|c| c.to_string());
            }
        }
        items.extend(pins);
        // Nets, rails and ports' nets, then each net's labels.
        let mut labelled = Vec::new();
        for (n, net) in input.nets.iter().enumerate() {
            let (kind, intent) = if let Some(r) = net.key.strip_prefix("rail:") {
                let rail = crate::id::Id::parse(r, "rail")
                    .ok()
                    .and_then(|r| p.conn.rails.get(&r))
                    .and_then(|r| r.item.as_ref().ok());
                (
                    Kind::Rail,
                    rail.map(|r| {
                        (
                            r.class.clone(),
                            r.voltage.clone(),
                            r.current.clone(),
                            BTreeSet::new(),
                        )
                    }),
                )
            } else if net.key.starts_with("port:") {
                (Kind::Port, None)
            } else {
                let file = crate::id::Id::parse(&net.key, "net")
                    .ok()
                    .and_then(|id| b.nets.get(&id))
                    .and_then(|n| n.item.as_ref().ok());
                (
                    Kind::Net,
                    file.map(|f| {
                        (
                            f.class.clone(),
                            f.voltage.clone(),
                            f.current.clone(),
                            f.tags.clone(),
                        )
                    }),
                )
            };
            let (class, voltage, current, tags) = intent.unwrap_or_default();
            let flat_nets: Vec<usize> = flat
                .get(&n)
                .map(|s| s.iter().copied().collect())
                .unwrap_or_default();
            let mut attrs = BTreeMap::new();
            let volts = voltage
                .as_deref()
                .map(str::to_owned)
                .or_else(|| (net.kind == NetKind::Ground).then(|| "0 V".to_owned()));
            if let Some(a) = quantity(volts.as_deref(), Dim::VOLTAGE) {
                attrs.insert("voltage".to_owned(), a);
            }
            if let Some(a) = quantity(current.as_deref(), Dim::CURRENT) {
                attrs.insert("current".to_owned(), a);
            }
            let class = class.map(|c| c.to_string()).or_else(|| {
                flat_nets
                    .first()
                    .and_then(|f| nl.nets[*f].class.as_ref().map(|c| c.to_string()))
            });
            let sheets: BTreeSet<&str> = layout
                .routes
                .get(&net.key)
                .map(|r| r.keys().map(String::as_str).collect())
                .unwrap_or_default();
            let item = Item {
                kind: Some(kind),
                key: net.key.clone(),
                name: net.name.clone(),
                net: Some(net.name.clone()),
                class,
                tags,
                input_net: Some(n),
                sheet: (sheets.len() == 1).then(|| sheets.iter().next().unwrap().to_string()),
                attrs: Attrs(attrs),
                flat_nets,
                ..Item::default()
            };
            if layout.labels.get(&net.key).is_some_and(|l| !l.is_empty()) {
                labelled.push(Item {
                    kind: Some(Kind::Label),
                    key: format!("label:{}", net.key),
                    ..item.clone()
                });
            }
            if kind == Kind::Port {
                let part = input
                    .parts
                    .iter()
                    .position(|x| x.key == net.key && matches!(x.kind, PartKind::Port { .. }));
                items.push(Item {
                    parts: part.into_iter().collect(),
                    region: part.and_then(|i| {
                        region_of
                            .get(input.parts[i].key.as_str())
                            .map(|s| (*s).to_owned())
                    }),
                    sheet: part.and_then(|i| {
                        layout
                            .placed
                            .get(&input.parts[i].key)
                            .map(|pl| pl.sheet.clone())
                    }),
                    ..item
                });
            } else {
                items.push(item);
            }
        }
        items.extend(labelled);
        for bus in &input.buses {
            items.push(Item {
                kind: Some(Kind::Bus),
                key: bus.key.clone(),
                name: bus.name.clone(),
                ..Item::default()
            });
        }
        for h in &input.harnesses {
            items.push(Item {
                kind: Some(Kind::Harness),
                key: h.key.clone(),
                name: h.name.clone(),
                ..Item::default()
            });
        }
        for (id, r) in &layout.regions {
            items.push(Item {
                kind: Some(Kind::Region),
                key: format!("region:{id}"),
                name: r.title.clone(),
                sheet: Some(r.sheet.clone()),
                ..Item::default()
            });
        }
        for (id, s) in &layout.sheets {
            items.push(Item {
                kind: Some(Kind::Sheet),
                key: format!("sheet:{id}"),
                name: s.name.clone(),
                sheet: Some(id.clone()),
                ..Item::default()
            });
        }
        Subjects { items, laid, nl }
    }

    /// The item keyed `key`.
    pub fn get(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.key == key)
    }
}
