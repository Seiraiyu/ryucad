//! An EDIF design: its pages' instances as components (a package's
//! sections one component, a unit each), its nets (merged by name across
//! pages, supply ports as rails, hidden power pins on theirs), its blocks
//! as instances of blocks of their own pages, and its pages as sheets.

use super::symbol::{Cell, has_pages, property, symbol, view_type};
use super::tree::{
    Name, array_members, bad, children, first, first_string, int, is, name, own_name, pt,
};
use crate::error::{Code, Result};
use crate::import::model::{
    Block, Bus, Component, Design, Drawing, Drawn, Instance, Key, LibCompSpec, Net, Note, To,
};
use crate::kicad::sexpr::Sexpr;
use crate::symbol::{PinType, Symbol};
use std::collections::{BTreeMap, BTreeSet};

/// Cells by (library id, cell id).
pub type Cells<'a> = BTreeMap<(String, String), Cell<'a>>;

/// What a design gives the import: the design, its parts' symbols and
/// library components (by `<library> <cell>`), and each component's
/// `PCB Footprint` name.
#[derive(Debug, Default)]
pub struct Built {
    pub design: Option<Design>,
    pub symbols: BTreeMap<String, Symbol>,
    pub components: BTreeMap<String, LibCompSpec>,
    /// By block and component key: the `PCB Footprint` it names.
    pub footprints: BTreeMap<(Key, Key), String>,
    /// Whether the design is a netlist (no pages, so no drawing).
    pub netlist: bool,
}

/// How deep blocks may nest.
const MAX_DEPTH: usize = 32;

/// Capture's own properties: not a part's parameters.
const CAPTURE_OWN: [&str; 18] = [
    "Designator",
    "Source Package",
    "PositionInPackage",
    "Implementation",
    "Implementation Type",
    "Implementation Path",
    "PCB Footprint",
    "Value",
    "Primitive",
    "Power Pins Visible",
    "Pin Numbers Visible",
    "Pin Names Visible",
    "Pin Names Rotate",
    "Name",
    "Part Reference",
    "Reference",
    "Graphic",
    "Number devices in Package",
];

/// An `(instanceRef …)`'s or `(viewRef … (cellRef C (libraryRef L)))`'s
/// cell: (library id, cell id); the library defaults to `lib`.
fn cell_ref(view_ref: &Sexpr, lib: &str) -> Result<(String, String)> {
    let c = first(view_ref, "cellRef")
        .ok_or_else(|| bad(view_ref.pos(), "a viewRef with no cellRef"))?;
    let cell = own_name(c)?.id;
    let l = first(c, "libraryRef")
        .map(|l| own_name(l).map(|n| n.id))
        .transpose()?
        .unwrap_or_else(|| lib.to_owned());
    Ok((l, cell))
}

/// The view of `cell` a viewRef names (its first when it names none
/// that exists).
fn view_named<'a>(cell: &Cell<'a>, view_ref: &Sexpr) -> &'a Sexpr {
    let want = own_name(view_ref).ok().map(|n| n.id);
    cell.views
        .iter()
        .find(|v| own_name(v).ok().map(|n| n.id) == want)
        .copied()
        .unwrap_or(cell.views[0])
}

/// A `transform`'s orientation matrix (rows, y up): EDIF's `MX` mirrors
/// across the x axis (y negated), `MY` across the y axis, and `MXR90` is
/// `R90·MX` (mirror first).
pub fn matrix(orientation: &str) -> Option<[[i64; 2]; 2]> {
    let r90 = [[0, -1], [1, 0]];
    let mul = |a: [[i64; 2]; 2], b: [[i64; 2]; 2]| {
        [
            [
                a[0][0] * b[0][0] + a[0][1] * b[1][0],
                a[0][0] * b[0][1] + a[0][1] * b[1][1],
            ],
            [
                a[1][0] * b[0][0] + a[1][1] * b[1][0],
                a[1][0] * b[0][1] + a[1][1] * b[1][1],
            ],
        ]
    };
    let mx = [[1, 0], [0, -1]];
    let my = [[-1, 0], [0, 1]];
    Some(match orientation.to_ascii_uppercase().as_str() {
        "R0" => [[1, 0], [0, 1]],
        "R90" => r90,
        "R180" => [[-1, 0], [0, -1]],
        "R270" => [[0, 1], [-1, 0]],
        "MX" => mx,
        "MY" => my,
        "MXR90" => mul(r90, mx),
        "MYR90" => mul(r90, my),
        _ => return None,
    })
}

/// A sheet's page: its key text, paper and lower left corner (EDIF
/// units scaled to nm).
struct Page {
    text: String,
    paper: String,
    corner: [i64; 2],
}

fn page_of(p: &Sexpr, unit: i64, index: usize) -> Result<Page> {
    let text = own_name(p)
        .map(|n| n.text)
        .unwrap_or_else(|_| format!("PAGE{}", index + 1));
    let rect = first(p, "pageSize")
        .or_else(|| first(p, "boundingBox"))
        .and_then(|s| first(s, "rectangle"));
    let (paper, corner) = match rect {
        Some(r) => {
            let pts: Vec<[i64; 2]> = children(r, "pt")
                .map(|q| pt(q, unit))
                .collect::<Result<_>>()?;
            match pts[..] {
                [a, b] => {
                    let (w, h) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs());
                    let (name, _) =
                        crate::kicad::hier::paper_of(Some(&crate::kicad::sch::Paper::User(w, h)));
                    (name.to_owned(), [a[0].min(b[0]), a[1].min(b[1])])
                }
                _ => ("a3".to_owned(), [0, 0]),
            }
        }
        None => ("a3".to_owned(), [0, 0]),
    };
    Ok(Page {
        text,
        paper,
        corner,
    })
}

/// A part's or block's drawing on its page.
fn drawn(inst: &Sexpr, page: &Page, sheet: usize, unit: i64) -> Result<Drawn> {
    let t = first(inst, "transform");
    let at = match t
        .and_then(|t| first(t, "origin"))
        .and_then(|o| first(o, "pt"))
    {
        Some(p) => pt(p, unit)?,
        None => [0, 0],
    };
    let o = t
        .and_then(|t| first(t, "orientation"))
        .and_then(|o| o.items().first())
        .and_then(Sexpr::text)
        .unwrap_or("R0");
    Ok(Drawn {
        sheet,
        at: [at[0] - page.corner[0], at[1] - page.corner[1]],
        matrix: matrix(o).ok_or_else(|| bad(inst.pos(), format!("an orientation {o:?}")))?,
    })
}

/// What a net's `joined` names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum End {
    /// A part's pin: its component key and pin number.
    Pin(Key, String),
    /// A block instance's port: the instance key and the port's text.
    Inst(Key, String),
    /// A page port (supply, hierarchical or off-page): its text.
    PagePort(String),
}

/// A component as it is read: its parts' units and their pins.
struct Part {
    of: String,
    refdes: String,
    value: Option<String>,
    parameters: BTreeMap<String, String>,
    footprint: Option<String>,
    /// Each unit: its port numbers by port id.
    units: BTreeMap<u32, BTreeMap<String, String>>,
    cell: (String, String),
}

struct Cx<'c, 'a> {
    cells: &'c Cells<'a>,
    source: &'c str,
    notes: Vec<Note>,
    symbols: BTreeMap<String, Symbol>,
    components: BTreeMap<String, LibCompSpec>,
    footprints: BTreeMap<(Key, Key), String>,
    blocks: BTreeMap<Key, Block>,
    rails: BTreeSet<String>,
    building: Vec<Key>,
    /// Each block's ports: their text by their identifier.
    port_ids: BTreeMap<Key, BTreeMap<String, String>>,
    /// Block instances' port references to ports their block doesn't
    /// declare (Clay's export gave its blocks one block's ports).
    lost_ports: BTreeSet<String>,
    /// Every supply's name seen (upper case): a block's port of one is
    /// that supply, not a port.
    supplies: BTreeSet<String>,
    /// Each block's ports that are supplies, by identifier.
    rail_ports: BTreeMap<Key, BTreeSet<String>>,
    unannotated: usize,
    empty_nets: Vec<String>,
}

impl Cx<'_, '_> {
    fn note(&mut self, code: Code, item: &str, message: &str, reason: Option<&str>) {
        let mut n = Note::warning(code, self.source, item, message);
        if let Some(r) = reason {
            n = n.with("reason", r);
        }
        self.notes.push(n);
    }

    /// [`Cx::note`] with details beside its reason.
    fn note_with(
        &mut self,
        code: Code,
        item: &str,
        message: &str,
        reason: &str,
        details: &[(&str, serde_json::Value)],
    ) {
        let mut n = Note::warning(code, self.source, item, message).with("reason", reason);
        for (k, v) in details {
            n = n.with(k, v);
        }
        self.notes.push(n);
    }

    /// The symbol and library component of a part cell, made once.
    fn part_symbol(&mut self, cell: &Cell) -> Result<String> {
        let key = cell.key();
        if !self.symbols.contains_key(&key) {
            self.symbols.insert(key.clone(), symbol(cell)?);
            super::symbol::view_notes(cell, self.source, &mut self.notes);
            let mut props = vec![("Reference".to_owned(), format!("{}?", cell.prefix()))];
            props.extend(
                cell.props
                    .iter()
                    .filter(|(k, _)| {
                        !CAPTURE_OWN.iter().any(|c| c.eq_ignore_ascii_case(k)) || k == "Value"
                    })
                    .cloned(),
            );
            let placeholder = crate::id::Id::parse("x", "placeholder").expect("an ID");
            let fields = crate::kicad::import::component(
                &props,
                crate::libcomp::LibRef::local(placeholder),
                Vec::new(),
            );
            self.components.insert(
                key.clone(),
                LibCompSpec {
                    symbol: key.clone(),
                    footprints: Vec::new(),
                    fields,
                },
            );
        }
        Ok(key)
    }

    /// A block of a view's pages (or its contents, a netlist's), keyed
    /// `key`, made once; `lib` is the library the view's cell is in.
    fn block(&mut self, key: &Key, cell: &Cell, view: &Sexpr) -> Result<()> {
        if self.blocks.contains_key(key) {
            return Ok(());
        }
        if self.building.contains(key) || self.building.len() >= MAX_DEPTH {
            return Err(bad(view.pos(), format!("block {} holds itself", key.key))
                .with("reason", "block_cycle"));
        }
        self.building.push(key.clone());
        let b = self.read_block(key, cell, view);
        self.building.pop();
        let b = b?;
        self.blocks.insert(key.clone(), b);
        Ok(())
    }

    fn read_block(&mut self, key: &Key, cell: &Cell, view: &Sexpr) -> Result<Block> {
        let unit = cell.unit;
        let lib = cell.lib.id.clone();
        let mut b = Block {
            name: cell.name.text.clone(),
            ..Block::default()
        };
        // The view's interface: supply ports are rails, the rest the
        // block's ports.
        let mut supply: BTreeMap<String, String> = BTreeMap::new();
        if let Some(i) = first(view, "interface") {
            for p in children(i, "port") {
                // An array port is a port per member (ryueda 22.C).
                let names: Vec<Name> =
                    match p.items().first().map(array_members).transpose()?.flatten() {
                        Some(m) => m,
                        None => vec![own_name(p)?],
                    };
                let props: Vec<(String, String)> = children(p, "property")
                    .map(property)
                    .collect::<Result<_>>()?;
                for n in names {
                    let is_supply = props.iter().any(|(k, v)| {
                        k.eq_ignore_ascii_case("PORTTYPE") && v.eq_ignore_ascii_case("supply")
                    });
                    if is_supply || self.supplies.contains(&n.text.to_uppercase()) {
                        supply.insert(n.id.clone(), n.text.to_uppercase());
                        self.supplies.insert(n.text.to_uppercase());
                        self.rail_ports
                            .entry(key.clone())
                            .or_default()
                            .insert(n.id.clone());
                    } else if !self.building[..self.building.len() - 1].is_empty() {
                        let dir = match first(p, "direction")
                            .and_then(|d| d.items().first())
                            .and_then(Sexpr::text)
                            .map(str::to_ascii_uppercase)
                            .as_deref()
                        {
                            Some("INPUT") => crate::conn::Direction::In,
                            Some("OUTPUT") => crate::conn::Direction::Out,
                            _ => crate::conn::Direction::Bidirectional,
                        };
                        self.port_ids
                            .entry(key.clone())
                            .or_default()
                            .insert(n.id.clone(), n.text.clone());
                        b.ports.insert(
                            Key::new("port", n.text.clone()),
                            crate::import::model::Port {
                                bus: None,
                                name: n.text.clone(),
                                direction: dir,
                            },
                        );
                    }
                }
            }
        }
        let contents = first(view, "contents");
        let pages: Vec<&Sexpr> = contents
            .map(|c| children(c, "page").collect())
            .unwrap_or_default();
        // A netlist: its contents are one page with no drawing.
        let pages: Vec<(&Sexpr, bool)> = if pages.is_empty() {
            contents.map(|c| vec![(c, false)]).unwrap_or_default()
        } else {
            pages.into_iter().map(|p| (p, true)).collect()
        };
        if pages.is_empty() {
            self.note(
                Code::ImportDropped,
                &b.name,
                "a block whose view holds no pages (its schematic isn't in the file): kept with its ports only",
                Some("block_without_pages"),
            );
            return Ok(b);
        }
        let mut drawing = Drawing::default();
        let mut parts: BTreeMap<Key, Part> = BTreeMap::new();
        // Instance id (per page) → its component key and unit.
        let mut of_inst: BTreeMap<(usize, String), (Key, u32)> = BTreeMap::new();
        let mut blocks_of: BTreeMap<(usize, String), Key> = BTreeMap::new();
        let mut nets: BTreeMap<String, BTreeSet<End>> = BTreeMap::new();
        let mut net_order: Vec<String> = Vec::new();
        // Each bundle's name and its member nets' names, in the pages'
        // order.
        let mut bundles: Vec<(String, Vec<String>)> = Vec::new();
        // Multi-section packages: (base designator, package) → key.
        let mut packages: BTreeMap<(String, String), Key> = BTreeMap::new();
        for (pi, (page, drawn_page)) in pages.iter().enumerate() {
            let pg = page_of(page, unit, pi)?;
            if *drawn_page {
                drawing.sheets.push((pg.text.clone(), pg.paper.clone()));
            }
            for inst in children(page, "instance") {
                let iname = own_name(inst)?;
                let Some(vr) = first(inst, "viewRef") else {
                    continue;
                };
                let ck = cell_ref(vr, &lib)?;
                let Some(icell) = self.cells.get(&ck) else {
                    self.note(
                        Code::ImportDropped,
                        &iname.text,
                        "an instance of a cell the file doesn't hold",
                        Some("no_cell"),
                    );
                    continue;
                };
                let props: Vec<(String, String)> = children(inst, "property")
                    .map(property)
                    .collect::<Result<_>>()?;
                let prop = |k: &str| {
                    props
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case(k))
                        .map(|(_, v)| v.clone())
                };
                let designator = first(inst, "designator")
                    .and_then(first_string)
                    .map(str::to_owned);
                let block = prop("HIERARCHICALBLOCK")
                    .is_some_and(|v| v.eq_ignore_ascii_case("YES"))
                    || icell.views.iter().any(|v| has_pages(v));
                if block {
                    // The block's view: its own (Capture's Implementation
                    // names its cell; the viewRef its view).
                    let impl_cell = prop("Implementation")
                        .and_then(|c| {
                            self.cells.values().find(|x| {
                                x.lib.id == ck.0
                                    && (x.name.text.eq_ignore_ascii_case(&c)
                                        || x.name.id.eq_ignore_ascii_case(&c))
                            })
                        })
                        .unwrap_or(icell);
                    let mut view = view_named(icell, vr);
                    if !has_pages(view)
                        && let Some(v) = impl_cell.views.iter().find(|v| {
                            has_pages(v)
                                && own_name(v).ok().map(|n| n.id)
                                    == own_name(view).ok().map(|n| n.id)
                        })
                    {
                        view = v;
                    }
                    let vname = own_name(view)?.text;
                    let bkey = Key::new(
                        "block",
                        format!("{}:{}:{vname}", impl_cell.lib.text, impl_cell.name.text),
                    );
                    let impl_cell = impl_cell.clone();
                    self.block(&bkey, &impl_cell, view)?;
                    let ikey = Key::new("instance", format!("{}:{}", pg.text, iname.id));
                    b.instances.insert(
                        ikey.clone(),
                        Instance {
                            of: bkey,
                            name: designator.clone().unwrap_or_else(|| iname.text.clone()),
                            ports: BTreeMap::new(),
                            overrides: BTreeMap::new(),
                        },
                    );
                    if *drawn_page {
                        drawing.parts.insert(
                            (ikey.clone(), None),
                            drawn(inst, &pg, drawing.sheets.len() - 1, unit)?,
                        );
                    }
                    blocks_of.insert((pi, iname.id.clone()), ikey);
                    continue;
                }
                if !icell.is_part() {
                    continue;
                }
                let sym = self.part_symbol(icell)?;
                let devices = icell.devices();
                let pos: u32 = prop("PositionInPackage")
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                let u = pos.saturating_add(1).min(devices.max(1));
                let mut refdes = designator.unwrap_or_else(|| format!("{}?", icell.prefix()));
                // A section's designator carries its letter (U1A).
                if devices > 1 {
                    let letter = char::from(b'A' + (pos as u8 % 26));
                    if refdes.ends_with(letter) && refdes.len() > 1 && !refdes.ends_with('?') {
                        refdes.pop();
                    }
                }
                // Its pin numbers: the portInstances', else the cell's.
                let mut numbers: BTreeMap<String, String> = icell
                    .ports
                    .iter()
                    .map(|p| (p.id.clone(), p.number.clone()))
                    .collect();
                for pi_ in children(inst, "portInstance") {
                    let n = own_name(pi_)?;
                    if let Some(d) = first(pi_, "designator").and_then(first_string) {
                        numbers.insert(n.id, d.to_owned());
                    }
                }
                let package = prop("Source Package").unwrap_or_else(|| icell.name.text.clone());
                let placeholder = refdes.ends_with('?');
                if placeholder {
                    self.unannotated += 1;
                }
                let ckey = match packages.get(&(refdes.clone(), package.clone())) {
                    Some(k) if devices > 1 && !placeholder => k.clone(),
                    _ => {
                        let k = Key::new("component", format!("{}:{}", pg.text, iname.id));
                        packages.insert((refdes.clone(), package.clone()), k.clone());
                        k
                    }
                };
                let part = parts.entry(ckey.clone()).or_insert_with(|| Part {
                    of: sym.clone(),
                    refdes: refdes.clone(),
                    value: prop("Value").filter(|v| !v.is_empty()),
                    parameters: props
                        .iter()
                        .filter(|(k, v)| {
                            !v.is_empty() && !CAPTURE_OWN.iter().any(|c| c.eq_ignore_ascii_case(k))
                        })
                        .cloned()
                        .collect(),
                    footprint: prop("PCB Footprint").filter(|v| !v.is_empty()),
                    units: BTreeMap::new(),
                    cell: ck.clone(),
                });
                if part.units.insert(u, numbers).is_some() {
                    self.note(
                        Code::ImportConnectionAmbiguous,
                        &refdes,
                        &format!("unit {u} placed twice: the last kept"),
                        Some("unit_pin"),
                    );
                }
                of_inst.insert((pi, iname.id.clone()), (ckey.clone(), u));
                if *drawn_page {
                    let unit_key = (devices > 1).then_some(u);
                    drawing.parts.insert(
                        (ckey, unit_key),
                        drawn(inst, &pg, drawing.sheets.len() - 1, unit)?,
                    );
                }
            }
            // Nets: the page's own, and each bundle's members (a bus,
            // made once the nets are).
            let mut members: Vec<&Sexpr> = Vec::new();
            for nb in children(page, "netBundle") {
                let bname = own_name(nb).map(|n| n.text).unwrap_or_default();
                let list = first(nb, "listOfNets");
                let inner: Vec<&Sexpr> = list
                    .map(|l| children(l, "net").collect())
                    .unwrap_or_default();
                for nested in list.into_iter().flat_map(|l| children(l, "netBundle")) {
                    let nname = own_name(nested).map(|n| n.text).unwrap_or_default();
                    self.note(
                        Code::ImportDropped,
                        &nname,
                        &format!(
                            "a bus (netBundle) inside bus {bname}'s list of nets: left out, its nets with it"
                        ),
                        Some("bus"),
                    );
                }
                if inner.is_empty() {
                    self.note(
                        Code::ImportDropped,
                        &bname,
                        "a bus (netBundle) with no list of nets: left out",
                        Some("bus"),
                    );
                    continue;
                }
                let names = inner
                    .iter()
                    .filter_map(|n| own_name(n).ok().map(|n| n.text))
                    .collect();
                bundles.push((bname, names));
                members.extend(inner);
            }
            for n in children(page, "net").chain(members) {
                let nm = own_name(n)?;
                let text = nm.text.clone();
                if !nets.contains_key(&text) {
                    net_order.push(text.clone());
                }
                let ends = nets.entry(text.clone()).or_default();
                let joined = first(n, "joined");
                let refs: Vec<&Sexpr> = joined
                    .map(|j| j.items().iter().collect())
                    .unwrap_or_default();
                if refs.is_empty() {
                    continue;
                }
                for r in refs {
                    if !(is(r, "portRef") || is(r, "globalPortRef")) {
                        continue;
                    }
                    // An array port's member, `(portRef (member D 3) …)`
                    // (ryueda 22.C, #1535): the member port `D[3]` the
                    // cell's array was expanded into.
                    let member = match r.items().first().filter(|m| is(m, "member")) {
                        Some(m) => {
                            let base = own_name(m)?;
                            let i = m
                                .items()
                                .get(1)
                                .map(int)
                                .transpose()?
                                .ok_or_else(|| bad(m.pos(), "a member with no index"))?;
                            Some((base, i))
                        }
                        None => None,
                    };
                    let port = match &member {
                        Some((base, i)) => Name {
                            id: format!("{}[{i}]", base.id),
                            text: format!("{}[{i}]", base.text),
                        },
                        None => own_name(r)?,
                    };
                    match first(r, "instanceRef").map(own_name).transpose()? {
                        Some(i) => {
                            if let Some((ckey, u)) = of_inst.get(&(pi, i.id.clone())) {
                                let found = parts[ckey]
                                    .units
                                    .get(u)
                                    .and_then(|m| m.get(&port.id))
                                    .cloned();
                                let number = match (found, &member) {
                                    (Some(n), _) => n,
                                    (None, None) => port.text.clone(),
                                    (None, Some((base, at))) => {
                                        // The array's size: its members the
                                        // cell has.
                                        let prefix = format!("{}[", base.id);
                                        let size = parts[ckey].units.get(u).map_or(0, |m| {
                                            m.keys().filter(|k| k.starts_with(&prefix)).count()
                                        });
                                        let net_name = nm.text.clone();
                                        if size == 0 {
                                            self.note(
                                                Code::ImportDropped,
                                                &net_name,
                                                "a bus port's member, of a port that isn't an array: left out of the net",
                                                Some("bus"),
                                            );
                                        } else {
                                            self.note_with(
                                                Code::ImportDropped,
                                                &net_name,
                                                &format!(
                                                    "member {at} of {}'s array port {}, which has {size}: left out of the net",
                                                    i.text, base.text
                                                ),
                                                "bus_member_out_of_range",
                                                &[
                                                    ("member", serde_json::json!(at)),
                                                    ("size", serde_json::json!(size)),
                                                    ("port", serde_json::json!(base.text)),
                                                ],
                                            );
                                        }
                                        continue;
                                    }
                                };
                                ends.insert(End::Pin(ckey.clone(), number));
                            } else if let Some(ik) = blocks_of.get(&(pi, i.id.clone())) {
                                ends.insert(End::Inst(ik.clone(), port.id.clone()));
                            }
                        }
                        None => {
                            let t = supply
                                .get(&port.id)
                                .cloned()
                                .unwrap_or_else(|| port.text.clone());
                            ends.insert(End::PagePort(t));
                        }
                    }
                }
            }
        }
        // Nets: a page port joins the net of its name (an off-page
        // connector, a hierarchical port) or makes it a rail (a supply).
        let mut by_port: BTreeMap<String, BTreeSet<End>> = BTreeMap::new();
        for (name, ends) in &nets {
            for e in ends {
                if let End::PagePort(p) = e {
                    by_port
                        .entry(p.clone())
                        .or_default()
                        .insert(End::PagePort(name.clone()));
                }
            }
        }
        // Union of nets that share a page port's name.
        let mut group: BTreeMap<String, String> = BTreeMap::new();
        for name in &net_order {
            let ends = &nets[name];
            let port = ends.iter().find_map(|e| match e {
                End::PagePort(p) => Some(p.clone()),
                _ => None,
            });
            group.insert(name.clone(), port.unwrap_or_else(|| name.clone()));
        }
        let supply_names: BTreeSet<String> = supply.values().cloned().collect();
        let mut merged: BTreeMap<String, BTreeSet<End>> = BTreeMap::new();
        let mut merged_order: Vec<String> = Vec::new();
        for name in &net_order {
            let g = group[name].clone();
            if !merged.contains_key(&g) {
                merged_order.push(g.clone());
            }
            merged
                .entry(g)
                .or_default()
                .extend(nets[name].iter().cloned());
        }
        for name in &merged_order {
            let ends = &merged[name];
            let real: Vec<&End> = ends
                .iter()
                .filter(|e| !matches!(e, End::PagePort(_)))
                .collect();
            if ends.is_empty() {
                self.empty_nets.push(name.clone());
                continue;
            }
            let to = if supply_names.contains(name) {
                self.rails.insert(name.clone());
                To::Rail(name.clone())
            } else if b.ports.contains_key(&Key::new("port", name.clone())) {
                To::Port(Key::new("port", name.clone()))
            } else {
                let k = Key::new("net", format!("{}:{name}", key.key));
                b.nets.insert(
                    k.clone(),
                    Net {
                        name: crate::kicad::names::sanitize(name),
                        ..Net::default()
                    },
                );
                To::Net(k)
            };
            for e in real {
                match e {
                    End::Pin(c, number) => {
                        pins_of(&mut b, c).insert(number.clone(), to.clone());
                    }
                    End::Inst(i, port_id) => {
                        let Some(inst) = b.instances.get_mut(i) else {
                            continue;
                        };
                        // The block's port of that identifier, by its text.
                        match self.port_ids.get(&inst.of).and_then(|m| m.get(port_id)) {
                            Some(text) => {
                                inst.ports
                                    .insert(Key::new("port", text.clone()), to.clone());
                            }
                            None if self
                                .rail_ports
                                .get(&inst.of)
                                .is_some_and(|r| r.contains(port_id)) => {}
                            None => {
                                self.lost_ports.insert(format!(
                                    "{}.{}",
                                    inst.name,
                                    port_id.trim_start_matches('&')
                                ));
                            }
                        }
                    }
                    End::PagePort(_) => {}
                }
            }
        }
        // Buses: each bundle over its members' nets (a member on a rail or
        // a port is no net of the block's, and left out of it).
        for (bname, names) in bundles {
            let mut keys: Vec<Key> = Vec::new();
            for n in &names {
                let Some(g) = group.get(n) else { continue };
                let k = Key::new("net", format!("{}:{g}", key.key));
                if b.nets.contains_key(&k) && !keys.contains(&k) {
                    keys.push(k);
                }
            }
            if keys.is_empty() {
                self.note(
                    Code::ImportDropped,
                    &bname,
                    "a bus (netBundle) whose members are no nets of the page: left out",
                    Some("bus"),
                );
                continue;
            }
            // A bundle of one name on two pages is one bus over both
            // pages' members, as nets of one name are one net.
            let bus = b
                .buses
                .entry(Key::new("bus", format!("{}:{bname}", key.key)))
                .or_insert_with(|| Bus {
                    name: crate::kicad::names::sanitize(&bname),
                    nets: Vec::new(),
                });
            for k in keys {
                if !bus.nets.contains(&k) {
                    bus.nets.push(k);
                }
            }
        }
        // Components, their hidden power pins on their rails.
        for (ck, p) in parts {
            let cell = &self.cells[&p.cell];
            let mut pins = b.components.remove(&ck).map(|c| c.pins).unwrap_or_default();
            for port in cell.ports.iter().filter(|q| q.ty == PinType::PowerIn) {
                for numbers in p.units.values() {
                    let number = numbers
                        .get(&port.id)
                        .cloned()
                        .unwrap_or_else(|| port.number.clone());
                    if let std::collections::btree_map::Entry::Vacant(e) = pins.entry(number) {
                        let rail = port.name.to_uppercase();
                        self.rails.insert(rail.clone());
                        e.insert(To::Rail(rail));
                    }
                }
            }
            // A multi-section part's symbol: a unit per section.
            let of = if cell.devices() > 1 {
                self.unit_symbol(cell, &p)?
            } else {
                p.of.clone()
            };
            if let Some(f) = &p.footprint {
                self.footprints.insert((key.clone(), ck.clone()), f.clone());
            }
            b.components.insert(
                ck,
                Component {
                    of,
                    refdes: p.refdes,
                    footprint: None,
                    value: p.value,
                    parameters: p.parameters,
                    tags: BTreeSet::new(),
                    pins,
                },
            );
        }
        if !drawing.sheets.is_empty() {
            b.drawing = Some(drawing);
        }
        Ok(b)
    }

    /// The symbol of a multi-section cell: a unit per section, a pin per
    /// section's number (a pin every section shares, such as a power pin,
    /// of no unit). A number two sections give different ports is said.
    fn unit_symbol(&mut self, cell: &Cell, p: &Part) -> Result<String> {
        let devices = cell.devices();
        let key = cell.key();
        let base = self.symbols[&key].clone();
        if base.units == devices {
            return Ok(key);
        }
        let mut s = base.clone();
        s.units = devices;
        s.pins.clear();
        for port in &cell.ports {
            let Some(pin) = base.pins.get(&port.number) else {
                continue;
            };
            let per: BTreeMap<u32, String> = (1..=devices)
                .map(|u| {
                    let n = p
                        .units
                        .get(&u)
                        .and_then(|m| m.get(&port.id))
                        .cloned()
                        .unwrap_or_else(|| port.number.clone());
                    (u, n)
                })
                .collect();
            let shared = per.values().collect::<BTreeSet<_>>().len() == 1;
            for (u, n) in per {
                let mut q = pin.clone();
                q.unit = (!shared).then_some(u);
                if let Some(old) = s.pins.get(&n)
                    && old.name != q.name
                {
                    self.note(
                        Code::ImportConnectionAmbiguous,
                        &p.refdes,
                        &format!("pin {n} is two sections' different pins"),
                        Some("unit_pin"),
                    );
                }
                s.pins.insert(n, q);
            }
        }
        self.symbols.insert(key.clone(), s);
        Ok(key)
    }
}

fn pins_of<'b>(b: &'b mut Block, c: &Key) -> &'b mut BTreeMap<String, To> {
    &mut b
        .components
        .entry(c.clone())
        .or_insert_with(|| Component {
            of: String::new(),
            refdes: String::new(),
            footprint: None,
            value: None,
            parameters: BTreeMap::new(),
            tags: BTreeSet::new(),
            pins: BTreeMap::new(),
        })
        .pins
}

/// The file's design: its `design` form's cell, the view of it holding
/// pages (or, a netlist, contents), read with every block below it.
pub fn build(edif: &Sexpr, cells: &Cells, source: &str, notes: &mut Vec<Note>) -> Result<Built> {
    let d = edif
        .items()
        .iter()
        .find(|s| is(s, "design"))
        .ok_or_else(|| bad(edif.pos(), "the file holds no design").with("reason", "no_pages"))?;
    let dname: Name = own_name(d)?;
    let cr = first(d, "cellRef").ok_or_else(|| bad(d.pos(), "a design with no cellRef"))?;
    let cell_id = name(
        cr.items()
            .first()
            .ok_or_else(|| bad(cr.pos(), "an empty cellRef"))?,
    )?
    .id;
    let lib_id = first(cr, "libraryRef")
        .map(own_name)
        .transpose()?
        .map(|n| n.id)
        .ok_or_else(|| bad(cr.pos(), "a design cellRef with no libraryRef"))?;
    let cell = cells
        .get(&(lib_id.clone(), cell_id.clone()))
        .ok_or_else(|| {
            bad(
                cr.pos(),
                format!("the design's cell {cell_id} isn't in the file"),
            )
        })?;
    let view = cell
        .views
        .iter()
        .find(|v| has_pages(v))
        .or_else(|| cell.views.iter().find(|v| first(v, "contents").is_some()))
        .copied()
        .ok_or_else(|| {
            bad(
                d.pos(),
                format!(
                    "the design's cell {} has no view with pages",
                    cell.name.text
                ),
            )
            .with("reason", "no_pages")
        })?;
    let netlist = !has_pages(view);
    let mut cx = Cx {
        cells,
        source,
        notes: Vec::new(),
        symbols: BTreeMap::new(),
        components: BTreeMap::new(),
        footprints: BTreeMap::new(),
        blocks: BTreeMap::new(),
        rails: BTreeSet::new(),
        building: Vec::new(),
        port_ids: BTreeMap::new(),
        lost_ports: BTreeSet::new(),
        supplies: BTreeSet::new(),
        rail_ports: BTreeMap::new(),
        unannotated: 0,
        empty_nets: Vec::new(),
    };
    let root = Key::new("block", "/");
    cx.block(&root, cell, view)?;
    let _ = view_type(view);
    if !cx.empty_nets.is_empty() {
        let list = cx.empty_nets.join(", ");
        cx.notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                &list,
                "nets that join nothing (wires to pins the export lost, or drawn alone)",
            )
            .with("reason", "empty_net")
            .with("count", cx.empty_nets.len()),
        );
    }
    if !cx.lost_ports.is_empty() {
        let list: Vec<String> = cx.lost_ports.iter().cloned().collect();
        cx.notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                &list.join(", "),
                "block instances' pins their block doesn't declare (the export lost them): left unjoined",
            )
            .with("reason", "block_port")
            .with("count", list.len()),
        );
    }
    if cx.unannotated > 0 {
        cx.notes.push(
            Note::warning(
                Code::ImportIgnored,
                source,
                "designators",
                &format!(
                    "{} parts not annotated (R?): ryueda numbers them",
                    cx.unannotated
                ),
            )
            .with("fields", ["designator.unannotated"]),
        );
    }
    if netlist {
        cx.notes.push(
            Note::warning(
                Code::ImportIgnored,
                source,
                "drawing",
                "a netlist with no pages: its parts are laid out afresh",
            )
            .with("fields", ["drawing"]),
        );
    }
    notes.append(&mut cx.notes);
    let mut blocks = cx.blocks;
    if let Some(r) = blocks.get_mut(&root) {
        r.name = dname.text.clone();
    }
    Ok(Built {
        design: Some(Design {
            name: dname.text,
            root,
            blocks,
            rails: cx.rails,
            classes: BTreeMap::new(),
            harnesses: Default::default(),
        }),
        symbols: cx.symbols,
        components: cx.components,
        footprints: cx.footprints,
        netlist,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad::sexpr::{Dialect, parse_with};

    fn fixture(name: &str) -> Sexpr {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/edif")
                .join(name),
        )
        .unwrap();
        parse_with(&text, Dialect::Edif).unwrap()
    }

    fn built(name: &str) -> (Built, Vec<Note>) {
        let e = fixture(name);
        let cells = super::super::symbol::cells(&e).unwrap();
        let mut notes = Vec::new();
        let b = build(&e, &cells, name, &mut notes).unwrap();
        (b, notes)
    }

    fn by_refdes(d: &Design) -> BTreeMap<String, &Component> {
        d.blocks[&d.root]
            .components
            .values()
            .map(|c| (c.refdes.clone(), c))
            .collect()
    }

    #[test]
    fn a_position_in_package_at_u32_max_is_read_not_overflowed() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/edif/capture-small.edf"),
        )
        .unwrap();
        let at = text
            .find("(rename POSITIONINPACKAGE \"PositionInPackage\")")
            .unwrap();
        let open = at + text[at..].find("(string \"").unwrap() + "(string \"".len();
        let close = open + text[open..].find('"').unwrap();
        let text = format!("{}4294967295{}", &text[..open], &text[close..]);
        let e = parse_with(&text, Dialect::Edif).unwrap();
        let cells = super::super::symbol::cells(&e).unwrap();
        build(&e, &cells, "x.edf", &mut Vec::new()).unwrap();
    }

    #[test]
    fn a_bus_member_reference_is_said_not_refused() {
        // (portRef (member D 3) …): an array port's member, which the
        // reader doesn't expand: the rest of the net and the design read.
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/edif/capture-small.edf"),
        )
        .unwrap()
        .replacen(
            "(net N25749\n              (joined\n",
            "(net N25749\n              (joined\n                (portRef (member D 3) (instanceRef INS101))\n",
            1,
        );
        assert!(text.contains("(member D 3)"));
        let e = parse_with(&text, Dialect::Edif).unwrap();
        let cells = super::super::symbol::cells(&e).unwrap();
        let mut notes = Vec::new();
        let d = build(&e, &cells, "x.edf", &mut notes)
            .unwrap()
            .design
            .unwrap();
        let c = by_refdes(&d);
        assert_eq!(c["R1"].pins["2"], c["C1"].pins["1"]);
        assert!(
            notes.iter().any(|n| n.0.error.details["reason"] == "bus"),
            "{notes:?}"
        );
    }

    #[test]
    fn a_member_reference_joins_its_members_pin_and_one_past_the_array_is_said() {
        // ryueda 22.C, #1535: `(portRef (member D 3) …)` is U1's pin D[3];
        // a block's array port's member joins its page and its parent.
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/edif/capture-array.edf"),
        )
        .unwrap();
        let e = parse_with(&text, Dialect::Edif).unwrap();
        let cells = super::super::symbol::cells(&e).unwrap();
        let mut notes = Vec::new();
        let d = build(&e, &cells, "x.edf", &mut notes)
            .unwrap()
            .design
            .unwrap();
        let c = by_refdes(&d);
        assert_eq!(c["U1"].pins["D[0]"], c["R1"].pins["1"], "{notes:?}");
        assert_eq!(c["U1"].pins["D[3]"], c["R2"].pins["1"]);
        assert_eq!(c["U1"].pins["Q[0]"], c["R3"].pins["1"]);
        assert_eq!(c["U1"].pins["Q[1]"], c["R4"].pins["1"]);
        assert_ne!(c["U1"].pins["D[0]"], c["U1"].pins["D[3]"]);
        let out: Vec<_> = notes
            .iter()
            .filter(|n| n.0.error.details["reason"] == "bus_member_out_of_range")
            .collect();
        assert_eq!(out.len(), 1, "{notes:?}");
        assert_eq!(out[0].0.error.details["member"], 9);
        assert_eq!(out[0].0.error.details["size"], 8);
        assert!(
            !notes.iter().any(|n| n.0.error.details["reason"] == "bus"),
            "{notes:?}"
        );
        // The block: its port B[1] joins R5 inside and Q1 outside.
        let sub = d
            .blocks
            .values()
            .find(|b| b.components.values().any(|x| x.refdes == "R5"))
            .unwrap();
        assert!(
            sub.ports.keys().any(|k| k.key == "B[1]"),
            "{:?}",
            sub.ports.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_net_bundle_is_a_bus_over_its_member_nets() {
        // N25749 drawn inside a netBundle DATA: its member net is read as
        // any net is (R1.2 with C1.1), and DATA is a bus over it.
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/edif/capture-small.edf"),
        )
        .unwrap();
        let at = text.find("(net N25749").unwrap();
        let mut depth = 0;
        let mut end = at;
        for (i, ch) in text[at..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = at + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let text = format!(
            "{}(netBundle DATA (listOfNets {})){}",
            &text[..at],
            &text[at..end],
            &text[end..]
        );
        let e = parse_with(&text, Dialect::Edif).unwrap();
        let cells = super::super::symbol::cells(&e).unwrap();
        let mut notes = Vec::new();
        let d = build(&e, &cells, "x.edf", &mut notes)
            .unwrap()
            .design
            .unwrap();
        let root = &d.blocks[&d.root];
        let c = by_refdes(&d);
        assert_eq!(c["R1"].pins["2"], c["C1"].pins["1"], "{notes:?}");
        let To::Net(n) = &c["R1"].pins["2"] else {
            panic!("{:?}", c["R1"].pins)
        };
        let bus = root
            .buses
            .values()
            .find(|b| b.name == "DATA")
            .expect("a bus");
        assert_eq!(bus.nets, std::slice::from_ref(n));
        assert!(
            !notes.iter().any(|n| n.0.error.details["reason"] == "bus"),
            "{notes:?}"
        );
    }

    /// capture-small with the net `net` (its first of the name from
    /// `from`) drawn inside `(netBundle {bundle} (listOfNets …))`, `extra`
    /// after the net in the list.
    fn bundled(text: &str, from: usize, net: &str, bundle: &str, extra: &str) -> String {
        let at = from + text[from..].find(&format!("(net {net}")).unwrap();
        let mut depth = 0;
        let mut end = at;
        for (i, ch) in text[at..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = at + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        format!(
            "{}(netBundle {bundle} (listOfNets {}{extra})){}",
            &text[..at],
            &text[at..end],
            &text[end..]
        )
    }

    #[test]
    fn a_net_bundle_on_two_pages_is_one_bus_over_both() {
        // DATA over N25749 on page 1 and over VOUT on page 2: one bus over
        // both, not page 2's alone.
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/edif/capture-small.edf"),
        )
        .unwrap();
        let text = bundled(&text, 0, "N25749", "DATA", "");
        let page2 = text.find("(page PAGE2").unwrap();
        let text = bundled(&text, page2, "VOUT", "DATA", "");
        let e = parse_with(&text, Dialect::Edif).unwrap();
        let cells = super::super::symbol::cells(&e).unwrap();
        let mut notes = Vec::new();
        let d = build(&e, &cells, "x.edf", &mut notes)
            .unwrap()
            .design
            .unwrap();
        let root = &d.blocks[&d.root];
        let c = by_refdes(&d);
        let To::Net(a) = &c["R1"].pins["2"] else {
            panic!("{:?}", c["R1"].pins)
        };
        let To::Net(v) = &c["R2"].pins["2"] else {
            panic!("{:?}", c["R2"].pins)
        };
        let buses: Vec<_> = root.buses.values().filter(|b| b.name == "DATA").collect();
        assert_eq!(buses.len(), 1, "{:?}", root.buses);
        assert_eq!(buses[0].nets, vec![a.clone(), v.clone()], "{notes:?}");
    }

    #[test]
    fn a_net_bundle_inside_a_list_of_nets_is_said() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/edif/capture-small.edf"),
        )
        .unwrap();
        let text = bundled(
            &text,
            0,
            "N25749",
            "DATA",
            " (netBundle INNER (listOfNets (net LOST (joined))))",
        );
        let e = parse_with(&text, Dialect::Edif).unwrap();
        let cells = super::super::symbol::cells(&e).unwrap();
        let mut notes = Vec::new();
        let d = build(&e, &cells, "x.edf", &mut notes)
            .unwrap()
            .design
            .unwrap();
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "bus"
                    && n.0.error.details["item"] == "INNER"),
            "{notes:?}"
        );
        // The outer bundle is still a bus.
        assert!(d.blocks[&d.root].buses.values().any(|b| b.name == "DATA"));
    }

    #[test]
    fn pages_and_instances_are_components() {
        let (b, notes) = built("capture-small.edf");
        let d = b.design.unwrap();
        let c = by_refdes(&d);
        assert_eq!(
            c.keys().collect::<Vec<_>>(),
            ["C1", "J1", "R1", "R2", "U1"],
            "{notes:?}"
        );
        assert_eq!(c["R1"].value.as_deref(), Some("10K"));
        assert_eq!(
            c["R1"].parameters.get("Tolerance").map(String::as_str),
            Some("1%")
        );
        let u1 = &b.symbols[&c["U1"].of];
        assert_eq!(u1.units, 2);
        assert_eq!(
            (u1.pins["3"].unit, u1.pins["5"].unit, u1.pins["8"].unit),
            (Some(1), Some(2), None)
        );
        let fp: BTreeMap<&str, &str> = b
            .footprints
            .iter()
            .map(|((_, k), v)| (d.blocks[&d.root].components[k].refdes.as_str(), v.as_str()))
            .collect();
        assert_eq!(fp["J1"], "JST2_SIDE_PTH");
        assert_eq!(fp["U1"], "SOIC8");
        assert!(b.components.contains_key("C:/LIB/MY.OLB RESISTOR"));
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.code == Code::ImportDemorganDropped)
        );
    }

    #[test]
    fn nets_rails_and_empty_joins() {
        let (b, notes) = built("capture-small.edf");
        let d = b.design.unwrap();
        let c = by_refdes(&d);
        assert!(
            d.rails.contains("GND") && d.rails.contains("VCC"),
            "{:?}",
            d.rails
        );
        assert_eq!(c["C1"].pins["2"], To::Rail("GND".into()));
        assert_eq!(c["U1"].pins["3"], To::Rail("VCC".into()));
        // N25749 joins R1.2 and C1.1.
        assert_eq!(c["R1"].pins["2"], c["C1"].pins["1"]);
        let To::Net(k) = &c["R1"].pins["2"] else {
            panic!()
        };
        assert_eq!(d.blocks[&d.root].nets[k].name, "N25749");
        // SIG, drawn on both pages, is one net: R1.1, J1.1, R2.1, U1.5.
        assert_eq!(c["R1"].pins["1"], c["R2"].pins["1"]);
        assert_eq!(c["R1"].pins["1"], c["U1"].pins["5"]);
        assert_eq!(c["J1"].pins["1"], c["R1"].pins["1"]);
        // U1's sections: A's output to its - input, B's to R2.2.
        assert_eq!(c["U1"].pins["1"], c["U1"].pins["2"]);
        assert_eq!(c["U1"].pins["7"], c["R2"].pins["2"]);
        // Hidden power pins on their rails.
        assert_eq!(c["U1"].pins["8"], To::Rail("VCC".into()));
        assert_eq!(c["U1"].pins["4"], To::Rail("GND".into()));
        let empty = notes
            .iter()
            .find(|n| n.0.error.details["reason"] == "empty_net")
            .unwrap();
        assert!(empty.0.error.message.contains("DANGLING"));
    }

    #[test]
    fn hierarchy_blocks_are_instances_of_their_pages() {
        let (b, notes) = built("capture-hier.edf");
        let d = b.design.unwrap();
        let root = &d.blocks[&d.root];
        let pwr = root.instances.values().find(|i| i.name == "PWR").unwrap();
        let j1 = root.components.values().find(|c| c.refdes == "J1").unwrap();
        assert_eq!(pwr.ports[&Key::new("port", "VIN")], j1.pins["1"]);
        assert_eq!(pwr.ports[&Key::new("port", "VOUT")], j1.pins["2"]);
        let block = &d.blocks[&pwr.of];
        assert_eq!(block.ports.len(), 2);
        let u1 = block.components.values().next().unwrap();
        assert_eq!(u1.pins["1"], To::Port(Key::new("port", "VIN")));
        assert_eq!(u1.pins["3"], To::Port(Key::new("port", "VOUT")));
        assert_eq!(u1.pins["2"], To::Rail("GND".into()));
        // A block whose view holds no pages: kept with its ports, said.
        let lost = root.instances.values().find(|i| i.name == "LOST").unwrap();
        assert_eq!(d.blocks[&lost.of].ports.len(), 1);
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "block_without_pages"),
            "{notes:?}"
        );
        assert!(
            root.drawing
                .as_ref()
                .unwrap()
                .parts
                .keys()
                .any(|(k, _)| k.kind == "instance")
        );
    }

    #[test]
    fn pages_are_sheets_and_transforms_places() {
        let (b, _) = built("capture-small.edf");
        let d = b.design.unwrap();
        let root = &d.blocks[&d.root];
        let dr = root.drawing.as_ref().unwrap();
        assert_eq!(
            dr.sheets,
            [
                ("PAGE1".to_owned(), "ansi_c".to_owned()),
                ("PAGE2".to_owned(), "ansi_b".to_owned())
            ]
        );
        let key = |r: &str| {
            root.components
                .iter()
                .find(|(_, c)| c.refdes == r)
                .unwrap()
                .0
                .clone()
        };
        let j1 = &dr.parts[&(key("J1"), None)];
        assert_eq!(
            (j1.sheet, j1.at, j1.matrix),
            (0, [101_600_000, (1520 - 30) * 254_000], [[0, 1], [-1, 0]])
        );
        let r2 = &dr.parts[&(key("R2"), None)];
        assert_eq!((r2.sheet, r2.matrix), (1, [[0, 1], [1, 0]]));
        assert!(
            dr.parts.contains_key(&(key("U1"), Some(1)))
                && dr.parts.contains_key(&(key("U1"), Some(2)))
        );
        assert_eq!(matrix("MX"), Some([[1, 0], [0, -1]]));
        assert_eq!(matrix("MYR90"), Some([[0, -1], [-1, 0]]));
    }
}
