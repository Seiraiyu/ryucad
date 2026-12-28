//! An agent's vocabulary for a block's schematic, both ways: designators
//! (`U3`, a unit `U1:2`), pins (`U3.VDD` by name, `U3.4` by number),
//! nets by name, rails (`rail:3V3`), ports (`port:SDA`), child instances
//! by ID; and instructions as text (`beside C1 U1 left`). The files hold
//! keys and IDs; these turn one into the other.

use crate::design::BlockFiles;
use crate::error::{Code, Error, Result};
use crate::project::Project;
use crate::schem::{Built, Of};
use ryusch::geom::Side;
use ryusch::layout::{Axis, IdiomChoice, IdiomKind, Instruction, NetStyle};

/// One block's names.
pub struct Names<'a> {
    pub p: &'a Project,
    pub b: &'a BlockFiles,
    pub built: &'a Built,
}

fn not_found(what: &str, text: &str, block: &BlockFiles) -> Error {
    Error::new(
        Code::NotFound,
        format!("block {} has no {what} {text}", block.id),
    )
    .with("reference", text)
    .with("block", &block.id)
}

/// Splits an instruction's text into words; double quotes hold spaces.
pub fn words(text: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if quoted {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{text:?} has an unclosed quote"),
        ));
    }
    if any {
        out.push(cur);
    }
    Ok(out)
}

impl Names<'_> {
    fn component(&self, text: &str) -> Option<String> {
        let by_refdes = self.b.components.iter().find(|(_, c)| {
            c.item
                .as_ref()
                .is_ok_and(|c| c.refdes.as_deref() == Some(text))
        });
        if let Some((id, _)) = by_refdes {
            return Some(id.to_string());
        }
        self.b
            .components
            .keys()
            .find(|id| id.as_str() == text)
            .map(|id| id.to_string())
    }

    /// The part key (or a component's, naming all its units) `text` names.
    pub fn part(&self, text: &str) -> Result<String> {
        if let Some(r) = text.strip_prefix("region:") {
            return self.region(r).map(|id| format!("region:{id}"));
        }
        if let Some(p) = text.strip_prefix("port:") {
            let block = self.b.block.item.as_ref().map_err(|e| e.clone())?;
            return block
                .port(p)
                .map(|id| format!("port:{id}"))
                .ok_or_else(|| not_found("port", p, self.b));
        }
        // A harness's connector (plan 18.C): `harness:<name or id>`.
        if let Some(h) = text.strip_prefix("harness:") {
            return self.harness(h).map(|key| format!("{key}#1"));
        }
        // A component by its ID alone, or a unit of it (ryueda 25.D): a bare
        // ID may be an instance's too, or another component's designator.
        if let Some(c) = text.strip_prefix("component:") {
            let (id, unit) = c.split_once(':').map_or((c, None), |(i, u)| (i, Some(u)));
            let known = self.b.components.keys().any(|k| k.as_str() == id);
            return match unit {
                _ if !known => Err(not_found("component", c, self.b)),
                Some(_) if self.built.input.part(c).is_none() => Err(not_found("unit", c, self.b)),
                _ => Ok(c.to_owned()),
            };
        }
        let iid = text.strip_prefix("instance:").unwrap_or(text);
        if let Some(id) = self.b.instances.keys().find(|k| k.as_str() == iid) {
            // A layer of a stack names the stack's one symbol.
            return Ok(format!("instance:{}", self.built.front(id)));
        }
        if let Some((c, unit)) = text.split_once(':')
            && let Some(id) = self.component(c)
        {
            let key = format!("{id}:{unit}");
            if self.built.input.part(&key).is_some() {
                return Ok(key);
            }
            return Err(not_found("unit", text, self.b));
        }
        if let Some(id) = self.component(text) {
            return Ok(id);
        }
        // As drawn: a unit's designator (U3B), a child block's name, unique.
        let drawn: Vec<&str> = self
            .built
            .input
            .parts
            .iter()
            .filter(|x| x.refdes == text)
            .map(|x| x.key.as_str())
            .collect();
        if let [one] = drawn.as_slice() {
            return Ok((*one).to_owned());
        }
        // A region's title on the block's layout.
        if let Ok(id) = self.region(text) {
            return Ok(format!("region:{id}"));
        }
        // Any other form ryueda prints of a component of this block
        // (ryueda 15.D): `mitayi/c17`, `pico:c17`, `<board>:C17`.
        if let Some(id) = self.of_block(text, crate::refs::Want::Component) {
            return Ok(id);
        }
        Err(not_found(
            "part (by designator, unit, instance, port: or as drawn)",
            text,
            self.b,
        ))
    }

    /// The region `text` names on the block's layout: an ID (`r3`), else
    /// a title one region has.
    pub fn region(&self, text: &str) -> Result<String> {
        let regions = match &self.b.layout {
            Some(Ok(l)) => &l.regions,
            _ => {
                return Err(Error::new(
                    Code::NotFound,
                    format!("block {} has no layout, so no region {text}", self.b.id),
                ));
            }
        };
        if regions.contains_key(text) {
            return Ok(text.to_owned());
        }
        let titled: Vec<&String> = regions
            .iter()
            .filter(|(_, r)| r.title == text)
            .map(|(id, _)| id)
            .collect();
        if let [one] = titled.as_slice() {
            return Ok((*one).clone());
        }
        let list: Vec<String> = regions
            .iter()
            .map(|(id, r)| format!("{id} ({})", r.title))
            .collect();
        Err(Error::new(
            Code::NotFound,
            format!(
                "block {} has no region {text}; its regions are {}",
                self.b.id,
                list.join(", ")
            ),
        )
        .with("regions", list))
    }

    /// The region a title instruction names: an ID (`r3`) as given, since
    /// the batch may make it, else a title one region has.
    pub fn region_id(&self, text: &str) -> Result<String> {
        let id = text
            .strip_prefix('r')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if id {
            return Ok(text.to_owned());
        }
        self.region(text)
    }

    /// The pin `text` (`U3.VDD`, `U3.4`) names: `<part key>/<number>`.
    pub fn pin(&self, text: &str) -> Result<String> {
        // `U3.VDD`, or the slash form ryueda prints (`J1/3`; ryueda 15.E).
        let (part, pin) = text
            .rsplit_once('.')
            .or_else(|| text.rsplit_once('/'))
            .ok_or_else(|| not_found("pin", text, self.b))?;
        let key = self.part(part)?;
        // By its name, or one part of a name like RXD0/MODE0: as written
        // first, then with overline markup aside (`U1.PB` is `U1.~{PB}`;
        // plan 18.A), so `Q` and `~{Q}` on one part each name their own.
        let names = |name: &str, want: &str| {
            name == want || (name.contains('/') && name.split('/').any(|n| n == want))
        };
        let want = ryusch::markup::plain(pin);
        let mut exact = Vec::new();
        let mut plain = Vec::new();
        for x in &self.built.input.parts {
            if x.key != key && !x.key.starts_with(&format!("{key}:")) {
                continue;
            }
            for p in &x.pins {
                if p.number == pin {
                    return Ok(format!("{}/{}", x.key, p.number));
                }
                if names(&p.name, pin) {
                    exact.push(format!("{}/{}", x.key, p.number));
                } else if names(&ryusch::markup::plain(&p.name), &want) {
                    plain.push(format!("{}/{}", x.key, p.number));
                }
            }
        }
        let hits = if exact.is_empty() { plain } else { exact };
        match hits.as_slice() {
            [one] => Ok(one.clone()),
            [] => Err(not_found("pin", text, self.b)),
            many => Err(Error::new(
                Code::InvalidParam,
                format!("{text} names {} pins; name one by number", many.len()),
            )
            .with("pins", many)),
        }
    }

    /// A pin or a part: what `near` is near.
    pub fn pin_or_part(&self, text: &str) -> Result<String> {
        match self.pin(text) {
            Ok(p) => Ok(p),
            Err(_) => self.part(text),
        }
    }

    /// What a word of `release` names: a part first, then `net:N`, an
    /// instruction's ID (`i7`), a net by name.
    fn released(&self, text: &str) -> Result<Released> {
        if let Some(n) = text.strip_prefix("net:") {
            return Ok(Released::Net(self.net(n)?));
        }
        let part = match self.part(text) {
            Ok(k) => return Ok(Released::Part(k)),
            Err(e) => e,
        };
        let id = text
            .strip_prefix('i')
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
        if id {
            return Ok(Released::Id(text.to_owned()));
        }
        self.net(text).map(Released::Net).map_err(|_| part)
    }

    /// The net key `text` names: a net of the block by name or ID, a rail
    /// (`rail:3V3`, or its name alone), a port's net (`port:SDA`).
    pub fn net(&self, text: &str) -> Result<String> {
        let input = &self.built.input;
        if let Some(r) = text.strip_prefix("rail:") {
            let id = self
                .p
                .conn
                .rail(r)
                .ok_or_else(|| not_found("rail", r, self.b))?;
            return Ok(format!("rail:{id}"));
        }
        if let Some(port) = text.strip_prefix("port:") {
            return self.part(&format!("port:{port}"));
        }
        if let Some(id) = self.b.net(text)? {
            return Ok(id.to_string());
        }
        if let Some(n) = input.nets.iter().find(|n| n.name == text) {
            return Ok(n.key.clone());
        }
        // Any other form ryueda prints (ryueda 15.D): a net's ID in
        // another case, its full reference, a rail by name alone.
        let full = if text.contains('/') {
            text.to_owned()
        } else {
            format!("{}/{text}", self.b.id)
        };
        if let Ok(c) = crate::refs::any(self.p, &full, crate::refs::Want::Node) {
            let rest = c.split_once('/').map_or(c.as_str(), |(_, r)| r);
            if let Some(r) = c
                .strip_prefix("rail:")
                .or_else(|| rest.strip_prefix("rail:"))
            {
                return Ok(format!("rail:{r}"));
            }
            if let Some(id) = self.of_block(&c, crate::refs::Want::Net) {
                return Ok(id);
            }
        }
        Err(not_found("net", text, self.b))
    }

    /// The ID `text` names in this block when [`crate::refs::any`] reads
    /// it as `<this block>/<id>`.
    fn of_block(&self, text: &str, want: crate::refs::Want) -> Option<String> {
        let c = crate::refs::any(self.p, text, want).ok()?;
        let (blk, id) = c.split_once('/')?;
        (blk == self.b.id.as_str() && !id.contains('/')).then(|| id.to_owned())
    }

    /// The bus `text` names (plan 2.C): `bus:<name or id>`, or a bus's
    /// name: its key `bus:<id>`.
    pub fn bus(&self, text: &str) -> Result<String> {
        let want = text.strip_prefix("bus:").unwrap_or(text);
        let buses = &self.built.input.buses;
        if let Some(b) = buses.iter().find(|b| b.key == format!("bus:{want}")) {
            return Ok(b.key.clone());
        }
        let named: Vec<&ryusch::input::Bus> = buses.iter().filter(|b| b.name == want).collect();
        if let [one] = named.as_slice() {
            return Ok(one.key.clone());
        }
        Err(not_found("bus", text, self.b))
    }

    /// The harness `text` names (plan 18.C): `harness:<name or id>`, or
    /// a harness's name: its key `harness:<id>`.
    pub fn harness(&self, text: &str) -> Result<String> {
        let want = text.strip_prefix("harness:").unwrap_or(text);
        let hs = &self.built.input.harnesses;
        if let Some(h) = hs.iter().find(|h| h.key == format!("harness:{want}")) {
            return Ok(h.key.clone());
        }
        let named: Vec<&ryusch::input::Harness> = hs.iter().filter(|h| h.name == want).collect();
        if let [one] = named.as_slice() {
            return Ok(one.key.clone());
        }
        Err(not_found("harness", text, self.b))
    }

    /// How a part key reads: a designator, a unit, an instance, a port or
    /// a harness's connector.
    pub fn part_text(&self, key: &str) -> String {
        if key.starts_with("instance:") {
            return key.to_owned();
        }
        if let Some(h) = key
            .strip_prefix("harness:")
            .and_then(|k| k.strip_suffix("#1"))
        {
            let key = format!("harness:{h}");
            return match self.built.input.harnesses.iter().find(|x| x.key == key) {
                Some(x) => format!("harness:{}", x.name),
                None => key,
            };
        }
        if let Some(id) = key.strip_prefix("port:") {
            let name = self
                .b
                .block
                .item
                .as_ref()
                .ok()
                .and_then(|b| b.ports.iter().find(|(k, _)| k.as_str() == id))
                .map_or(id.to_owned(), |(_, p)| p.name.clone());
            return format!("port:{name}");
        }
        let (comp, unit) = match key.split_once(':') {
            Some((c, u)) => (c, Some(u)),
            None => (key, None),
        };
        let refdes = self
            .b
            .components
            .iter()
            .find(|(k, _)| k.as_str() == comp)
            .and_then(|(_, c)| c.item.as_ref().ok()?.refdes.clone())
            .unwrap_or_else(|| comp.to_owned());
        match unit {
            Some(u) => format!("{refdes}:{u}"),
            None => refdes,
        }
    }

    pub fn net_text(&self, key: &str) -> String {
        if let Some(port) = key.strip_prefix("port:") {
            return self.part_text(&format!("port:{port}"));
        }
        // A bus by its name, `bus:` before it where a net has that name or
        // the name doesn't read back as the bus (plan 2.C).
        if key.starts_with("bus:") {
            let input = &self.built.input;
            return match input.buses.iter().find(|b| b.key == key) {
                Some(b) => {
                    let clash = input.nets.iter().any(|n| n.name == b.name)
                        || self.bus(&b.name).ok().as_deref() != Some(key);
                    if clash {
                        format!("bus:{}", b.name)
                    } else {
                        b.name.clone()
                    }
                }
                None => key.to_owned(),
            };
        }
        match self.built.input.nets.iter().find(|n| n.key == key) {
            Some(n) if key.starts_with("rail:") => format!("rail:{}", n.name),
            Some(n) => n.name.clone(),
            None => key.to_owned(),
        }
    }

    fn quote(s: &str) -> String {
        if s.contains(char::is_whitespace) || s.is_empty() {
            format!("\"{s}\"")
        } else {
            s.to_owned()
        }
    }

    /// A finding's fixes (`ryusch::lint::Finding::fixes`) as batches of
    /// text an agent sends back.
    pub fn fixes(&self, fixes: &[Vec<Instruction>]) -> Vec<Vec<String>> {
        fixes
            .iter()
            .map(|batch| batch.iter().map(|i| self.text(i)).collect())
            .collect()
    }

    /// The same, for a finding as JSON (a description's): its `fixes`
    /// written as text in place.
    pub fn fixes_in(&self, finding: &mut serde_json::Value) {
        let Some(v) = finding.get("fixes").cloned() else {
            return;
        };
        if let Ok(f) = serde_json::from_value::<Vec<Vec<Instruction>>>(v) {
            finding["fixes"] = serde_json::json!(self.fixes(&f));
        }
    }

    /// An instruction as text an agent sends back.
    pub fn text(&self, i: &Instruction) -> String {
        // A pin subject (a pin-level align's) as `U2.SCL`: by its name
        // where no other pin of its part has it, else by its number (a
        // child block's pins are numbered by random IDs).
        let pin_text = |p: &str, n: &str| -> String {
            let pins = self
                .built
                .input
                .parts
                .iter()
                .find(|x| x.key == p)
                .map(|x| &x.pins[..])
                .unwrap_or_default();
            let name = pins
                .iter()
                .find(|x| x.number == n)
                .map(|x| x.name.as_str())
                .filter(|m| !m.is_empty() && pins.iter().filter(|x| x.name == *m).count() == 1);
            format!("{}.{}", self.part_text(p), name.unwrap_or(n))
        };
        let parts = |l: &[String]| {
            l.iter()
                .map(|k| match k.rsplit_once('/') {
                    Some((p, n)) => Self::quote(&pin_text(p, n)),
                    None => Self::quote(&self.part_text(k)),
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let side = |s: Side| match s {
            Side::Left => "left",
            Side::Right => "right",
            Side::Up => "above",
            Side::Down => "below",
        };
        match i {
            Instruction::Sheet { parts: l, sheet } => {
                format!("sheet {} {}", parts(l), Self::quote(sheet))
            }
            Instruction::Beside {
                parts: l,
                of,
                side: s,
            } => {
                format!(
                    "beside {} {} {}",
                    parts(l),
                    Self::quote(&self.part_text(of)),
                    side(*s)
                )
            }
            Instruction::Near { parts: l, to } => {
                let to = match to.rsplit_once('/') {
                    Some((k, n)) => format!("{}.{n}", self.part_text(k)),
                    None => self.part_text(to),
                };
                format!("near {} {}", parts(l), Self::quote(&to))
            }
            Instruction::Align { parts: l, axis } => format!(
                "align {} {}",
                parts(l),
                if *axis == Axis::Row { "row" } else { "column" }
            ),
            Instruction::Group { parts: l } => format!("group {}", parts(l)),
            Instruction::Edge { parts: l, side: s } => format!(
                "edge {} {}",
                parts(l),
                match s {
                    Side::Up => "top",
                    Side::Down => "bottom",
                    s => side(*s),
                }
            ),
            Instruction::Orient {
                parts: l,
                rotation,
                mirror,
            } => format!(
                "orient {} {rotation}{}",
                parts(l),
                if *mirror { " mirror" } else { "" }
            ),
            Instruction::Net {
                net, bus: Some(b), ..
            } => format!(
                "net {} bus {}",
                Self::quote(&self.net_text(net)),
                Self::quote(&self.net_text(b))
            ),
            Instruction::Net {
                net, style, force, ..
            } => format!(
                "net {} {}{}",
                Self::quote(&self.net_text(net)),
                match style {
                    NetStyle::Wire => "wire",
                    NetStyle::Label => "label",
                    NetStyle::Port => "port",
                    NetStyle::Grouped => "grouped",
                    NetStyle::Bus => "bus",
                },
                if *force { " force" } else { "" }
            ),
            Instruction::Label {
                net,
                at,
                side: s,
                within,
            } => {
                let net = Self::quote(&self.net_text(net));
                match (at, within) {
                    (Some(pin), _) => {
                        let pin = match pin.rsplit_once('/') {
                            Some((k, n)) => pin_text(k, n),
                            None => self.part_text(pin),
                        };
                        match s {
                            Some(x) => {
                                format!("label {net} at {} {}", Self::quote(&pin), side(*x))
                            }
                            None => format!("label {net} at {}", Self::quote(&pin)),
                        }
                    }
                    (_, Some(w)) => {
                        // A region by its title where that names it back,
                        // as `note` writes it.
                        let w = match w.strip_prefix("region:") {
                            Some(id) => match &self.b.layout {
                                Some(Ok(l)) => l
                                    .regions
                                    .get(id)
                                    .filter(|r| self.region(&r.title).ok().as_deref() == Some(id))
                                    .map_or_else(|| w.clone(), |r| r.title.clone()),
                                _ => w.clone(),
                            },
                            None => w.clone(),
                        };
                        format!("label {net} in {}", Self::quote(&w))
                    }
                    _ => format!("label {net}"),
                }
            }
            Instruction::Idiom { parts: l, kind } => format!(
                "idiom {} {}",
                parts(l),
                match kind {
                    IdiomChoice::None => "none",
                    IdiomChoice::Kind(k) => k.as_str(),
                }
            ),
            Instruction::Flow { parts: l } => format!("flow {} reversed", parts(l)),
            Instruction::Shift {
                parts: l,
                side: s,
                steps,
                alone,
            } => format!(
                "shift {} {} {steps}{}",
                parts(l),
                match s {
                    Side::Up => "up",
                    Side::Down => "down",
                    Side::Left => "left",
                    Side::Right => "right",
                },
                if *alone { " alone" } else { "" }
            ),
            Instruction::Region { title, parts: l } => {
                format!("region {} {}", Self::quote(title), parts(l))
            }
            Instruction::RegionNone { parts: l } => format!("region none {}", parts(l)),
            Instruction::Title { region, title } => {
                format!("region {region} title {}", Self::quote(title))
            }
            Instruction::Paper {
                sheet,
                size,
                orientation,
            } => format!(
                "paper {} {size}{}",
                Self::quote(sheet),
                match orientation {
                    Some(ryusch::layout::Orientation::Landscape) => " landscape",
                    Some(ryusch::layout::Orientation::Portrait) => " portrait",
                    None => "",
                }
            ),
            Instruction::Text {
                parts: l,
                field,
                side: s,
            } => {
                format!("text {} {} {}", parts(l), field.as_str(), side(*s))
            }
            Instruction::Note { on, text } => {
                // A region by its title where that names it back, a sheet
                // by its ID.
                let on = match on.strip_prefix("region:") {
                    Some(id) => match &self.b.layout {
                        Some(Ok(l)) => l
                            .regions
                            .get(id)
                            .filter(|r| self.region(&r.title).ok().as_deref() == Some(id))
                            .map_or_else(|| on.clone(), |r| r.title.clone()),
                        _ => on.clone(),
                    },
                    None => on.clone(),
                };
                format!("note {} {}", Self::quote(&on), Self::quote(text))
            }
        }
    }
}

/// What a batch's text says: an instruction, or `release` of subjects.
#[derive(Debug, PartialEq)]
pub enum Said {
    Do(Instruction),
    Release(Vec<Released>),
    /// `sheet rename S NAME`: a sheet (by ID or name) given a new name.
    RenameSheet {
        from: String,
        to: String,
    },
}

/// What `release` names: a part (every instruction naming it), one
/// instruction by its ID, or a net (its style instructions).
#[derive(Debug, PartialEq)]
pub enum Released {
    Part(String),
    Id(String),
    Net(String),
}

/// A `shift` step: 1.27 mm, half the 2.54 mm pin pitch.
pub const SHIFT_STEP_NM: i64 = ryusch::geom::GRID;

/// `shift`'s amount: whole steps (`4`), or a length of whole steps
/// (`10.16mm` is 8; ryueda 15.E, #1481). A length between steps is
/// refused naming the nearest two; `None` for text that is neither.
fn shift_steps(t: &str) -> Result<Option<u16>> {
    if let Ok(n) = t.parse::<u16>() {
        return Ok(Some(n));
    }
    if !t.bytes().any(|b| b.is_ascii_alphabetic()) {
        return Ok(None);
    }
    let Ok(nm) = crate::coord::nm(&serde_json::Value::from(t), crate::units::Unit::Mm) else {
        return Ok(None);
    };
    if nm % SHIFT_STEP_NM != 0 {
        let below = nm.div_euclid(SHIFT_STEP_NM) * SHIFT_STEP_NM;
        let mm = |v: i64| crate::textconv::mm(v).replace(' ', "");
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "{t} isn't a whole number of shift steps (1.27 mm, half the 2.54 mm pin pitch): give {} or {}",
                mm(below),
                mm(below + SHIFT_STEP_NM)
            ),
        )
        .with("param", "steps"));
    }
    Ok(u16::try_from(nm / SHIFT_STEP_NM).ok())
}

fn usage(text: &str, form: &str) -> Error {
    Error::new(
        Code::InvalidParam,
        format!("{text:?} isn't an instruction; write {form}"),
    )
    .with("instruction", text)
    .with("form", form)
}

/// The instruction forms, for refusals and help.
pub const FORMS: &[&str] = &[
    "sheet X... SHEET",
    "sheet rename SHEET NAME",
    "beside X... Y left|right|above|below",
    "near X... P (a pin U1.VDD or a part; several parts and a pin: one network off the pin; port:NAME and a pin: the flag on its row)",
    "align X... row|column (X a part, or a pin U1.SCL or U1/3 to line pins up; the first is the lead and stays)",
    "group X...",
    "edge X... left|right|top|bottom",
    "orient X... 0|90|180|270 [mirror]",
    "text X... refdes|value|both left|right|above|below",
    "net N wire|label|port|grouped|bus (grouped: wire within regions, label between; a bus by its name or bus:NAME; wire force: a wire however crowded or long, never through a part)",
    "net N bus BUS (a net in more than one bus: the bus it is drawn in)",
    "label N at PIN [left|right|above|below] | label N in REGION|SHEET (any number a net; a rail's is its port)",
    "note REGION|SHEET TEXT (one line, up to 120 characters; {property} filled)",
    "idiom X... KIND|none",
    "flow X... reversed",
    "shift X... up|down|left|right STEPS [alone] (a move only; alone: exactly the parts named, else each takes the parts it leads along; a step is 1.27 mm, half the 2.54 mm pin pitch, or give a length of whole steps: 10.16mm)",
    "release X...|ID|net:N",
    "region TITLE X... | region none X... | region REGION title TITLE (region rename REGION TITLE reads so) (X may be a region)",
    "paper SHEET SIZE [landscape|portrait]",
];

impl Names<'_> {
    /// Reads one instruction's text in this block's terms.
    pub fn read(&self, text: &str) -> Result<Said> {
        let w = words(text)?;
        let Some((verb, rest)) = w.split_first() else {
            return Err(usage(text, FORMS.join("; ").as_str()));
        };
        let form = FORMS
            .iter()
            .find(|f| f.split(' ').next() == Some(verb.as_str()))
            .copied()
            .ok_or_else(|| usage(text, &FORMS.join("; ")))?;
        let many = |l: &[String]| -> Result<Vec<String>> {
            if l.is_empty() {
                return Err(usage(text, form));
            }
            l.iter().map(|x| self.part(x)).collect()
        };
        let last = |n: usize| -> Result<(&[String], &[String])> {
            if rest.len() <= n {
                return Err(usage(text, form));
            }
            Ok(rest.split_at(rest.len() - n))
        };
        let side = |s: &str| -> Result<Side> {
            Ok(match s {
                "left" => Side::Left,
                "right" => Side::Right,
                "above" | "up" | "top" => Side::Up,
                "below" | "down" | "bottom" => Side::Down,
                _ => return Err(usage(text, form)),
            })
        };
        Ok(Said::Do(match verb.as_str() {
            "release" => {
                if rest.is_empty() {
                    return Err(usage(text, form));
                }
                let mut out = Vec::new();
                for x in rest {
                    out.push(self.released(x)?);
                }
                return Ok(Said::Release(out));
            }
            // A region's title by its ID (plan 3.A): lasting, applied after
            // the batch's regions are made.
            "region" if rest.get(1).is_some_and(|w| w == "title") => {
                let [region, _, title] = rest else {
                    return Err(usage(text, "region REGION title TITLE"));
                };
                Instruction::Title {
                    region: self.region_id(region)?,
                    title: title.clone(),
                }
            }
            "region" if rest.first().is_some_and(|w| w == "rename") => {
                let [_, region, title] = rest else {
                    return Err(usage(text, "region rename REGION TITLE"));
                };
                Instruction::Title {
                    region: self.region_id(region)?,
                    title: title.clone(),
                }
            }
            "region" if rest.first().is_some_and(|w| w == "none") => Instruction::RegionNone {
                parts: many(&rest[1..])?,
            },
            "region" => {
                let Some((title, x)) = rest.split_first() else {
                    return Err(usage(text, form));
                };
                Instruction::Region {
                    title: title.clone(),
                    parts: many(x)?,
                }
            }
            "note" => {
                let Some((on, words)) = rest.split_first() else {
                    return Err(usage(text, "note REGION|SHEET TEXT"));
                };
                let note = words.join(" ");
                let length = note.chars().count();
                if length > ryusch::layout::NOTE_MAX {
                    let limit = ryusch::layout::NOTE_MAX;
                    return Err(Error::new(
                        Code::NoteTooLong,
                        format!("a note holds at most {limit} characters; this one has {length}"),
                    )
                    .with("limit", limit)
                    .with("length", length)
                    .with("instruction", text));
                }
                if note.trim().is_empty() || note.contains(['\n', '\r']) {
                    return Err(usage(
                        text,
                        "note REGION|SHEET TEXT (one line of 1 to 120 characters)",
                    ));
                }
                let on = if let Some(id) = on.strip_prefix("region:") {
                    format!("region:{}", self.region(id)?)
                } else if let Ok(id) = self.region(on) {
                    format!("region:{id}")
                } else {
                    // A sheet by its ID or its name; any other name is
                    // kept as said, unresolved until a sheet takes it.
                    match &self.b.layout {
                        Some(Ok(l)) => l
                            .sheets
                            .iter()
                            .find(|(id, x)| *id == on || x.name == *on)
                            .map(|(id, _)| id.clone()),
                        _ => None,
                    }
                    .unwrap_or_else(|| on.clone())
                };
                Instruction::Note { on, text: note }
            }
            "paper" => {
                let (sheet, size, orientation) = match rest {
                    [s, z] => (s, z, None),
                    [s, z, o] => (
                        s,
                        z,
                        Some(match o.as_str() {
                            "landscape" => ryusch::layout::Orientation::Landscape,
                            "portrait" => ryusch::layout::Orientation::Portrait,
                            _ => return Err(usage(text, form)),
                        }),
                    ),
                    _ => return Err(usage(text, form)),
                };
                // A sheet's name reads as its ID.
                let sheet = match &self.b.layout {
                    Some(Ok(l)) => l
                        .sheets
                        .iter()
                        .find(|(id, x)| *id == sheet || x.name == *sheet)
                        .map(|(id, _)| id.clone()),
                    _ => None,
                }
                .unwrap_or_else(|| sheet.clone());
                Instruction::Paper {
                    sheet,
                    size: size.clone(),
                    orientation,
                }
            }
            "sheet" if rest.first().is_some_and(|w| w == "rename") => {
                let [_, from, to] = rest else {
                    return Err(usage(text, "sheet rename SHEET NAME"));
                };
                return Ok(Said::RenameSheet {
                    from: from.clone(),
                    to: to.clone(),
                });
            }
            "sheet" => {
                let (x, s) = last(1)?;
                // A sheet's ID names that sheet; anything else is a name.
                let sheet = match &self.b.layout {
                    Some(Ok(l)) => l.sheets.get(&s[0]).map(|x| x.name.clone()),
                    _ => None,
                }
                .unwrap_or_else(|| s[0].clone());
                Instruction::Sheet {
                    parts: many(x)?,
                    sheet,
                }
            }
            "beside" => {
                let (x, t) = last(2)?;
                Instruction::Beside {
                    parts: many(x)?,
                    of: self.part(&t[0])?,
                    side: side(&t[1])?,
                }
            }
            "near" => {
                let (x, t) = last(1)?;
                Instruction::Near {
                    parts: many(x)?,
                    to: self.pin_or_part(&t[0])?,
                }
            }
            "align" => {
                let (x, t) = last(1)?;
                // A subject with a pin (`J1.3`, `U2.SCL`) lines up by that
                // pin: every subject then must be one.
                // `J1/3` reads as a part too (ryueda 15.D's forms), but
                // names its pin: a pin it is (ryueda 15.E).
                let pins = x
                    .iter()
                    .any(|w| self.pin(w).is_ok() && (self.part(w).is_err() || !w.contains('.')));
                let subjects = if pins {
                    x.iter().map(|w| self.pin(w)).collect::<Result<Vec<_>>>()?
                } else {
                    many(x)?
                };
                if subjects.is_empty() {
                    return Err(usage(text, form));
                }
                Instruction::Align {
                    parts: subjects,
                    axis: match t[0].as_str() {
                        "row" => Axis::Row,
                        "column" => Axis::Column,
                        _ => return Err(usage(text, form)),
                    },
                }
            }
            "group" => Instruction::Group { parts: many(rest)? },
            "edge" => {
                let (x, t) = last(1)?;
                Instruction::Edge {
                    parts: many(x)?,
                    side: side(&t[0])?,
                }
            }
            "text" => {
                let (x, t) = last(2)?;
                let field = match t[0].as_str() {
                    "refdes" => ryusch::layout::TextField::Refdes,
                    "value" => ryusch::layout::TextField::Value,
                    "both" => ryusch::layout::TextField::Both,
                    _ => return Err(usage(text, form)),
                };
                Instruction::Text {
                    parts: many(x)?,
                    field,
                    side: side(&t[1])?,
                }
            }
            "orient" => {
                let mirror = rest.last().is_some_and(|x| x == "mirror");
                let body = if mirror {
                    &rest[..rest.len() - 1]
                } else {
                    rest
                };
                let Some((r, x)) = body.split_last() else {
                    return Err(usage(text, form));
                };
                let rotation: u16 = r
                    .parse()
                    .ok()
                    .filter(|r| [0, 90, 180, 270].contains(r))
                    .ok_or_else(|| usage(text, form))?;
                Instruction::Orient {
                    parts: many(x)?,
                    rotation,
                    mirror,
                }
            }
            "net" => {
                // Plan 18.C: the bus a net in more than one is drawn in.
                let named_bus = if rest.len() == 3 && rest[1] == "bus" {
                    Some((self.net(&rest[0])?, self.bus(&rest[2])?))
                } else {
                    None
                };
                if let Some((net, bus)) = named_bus {
                    Instruction::Net {
                        net,
                        style: NetStyle::Bus,
                        bus: Some(bus),
                        force: false,
                    }
                } else {
                    let long = ["wire", "within", "regions,", "label", "between"];
                    // `net N wire force` (ryueda 15.E): drawn past the
                    // crowding and length limits.
                    let force = rest.len() == 3 && rest[1] == "wire" && rest[2] == "force";
                    let rest = if force { &rest[..2] } else { rest };
                    let style_words: Vec<&str> = rest.iter().skip(1).map(String::as_str).collect();
                    let style = if style_words == long {
                        NetStyle::Grouped
                    } else {
                        if rest.len() != 2 {
                            return Err(usage(text, form));
                        }
                        match rest[1].as_str() {
                            "wire" => NetStyle::Wire,
                            "label" => NetStyle::Label,
                            "port" => NetStyle::Port,
                            "grouped" => NetStyle::Grouped,
                            "bus" => NetStyle::Bus,
                            _ => return Err(usage(text, form)),
                        }
                    };
                    // A net first; a bus by `bus:NAME`, or by its name where no
                    // net has it (plan 2.C).
                    let net = if rest[0].starts_with("bus:") {
                        self.bus(&rest[0])?
                    } else {
                        match self.net(&rest[0]) {
                            Ok(n) => n,
                            Err(e) => self.bus(&rest[0]).map_err(|_| e)?,
                        }
                    };
                    if style == NetStyle::Bus && !net.starts_with("bus:") {
                        return Err(usage(
                            text,
                            "net BUS bus: only a bus is drawn as one (bus:NAME)",
                        ));
                    }
                    Instruction::Net {
                        net,
                        style,
                        bus: None,
                        force,
                    }
                }
            }
            "label" => {
                let form = "label N at PIN [left|right|above|below] | label N in REGION|SHEET";
                let (net, rest2) = rest.split_first().ok_or_else(|| usage(text, form))?;
                let net = self.net(net)?;
                match rest2 {
                    [w, pin] | [w, pin, _] if w == "at" => {
                        let at = self.pin(pin)?;
                        let side = match rest2.get(2) {
                            Some(s) => Some(side(s)?),
                            None => None,
                        };
                        Instruction::Label {
                            net,
                            at: Some(at),
                            side,
                            within: None,
                        }
                    }
                    [w, place] if w == "in" => {
                        let within = if let Some(id) = place.strip_prefix("region:") {
                            format!("region:{}", self.region(id)?)
                        } else if let Ok(id) = self.region(place) {
                            format!("region:{id}")
                        } else {
                            // A sheet by ID or name, as `note` reads one.
                            match &self.b.layout {
                                Some(Ok(l)) => l
                                    .sheets
                                    .iter()
                                    .find(|(id, x)| *id == place || x.name == *place)
                                    .map(|(id, _)| id.clone()),
                                _ => None,
                            }
                            .unwrap_or_else(|| place.clone())
                        };
                        Instruction::Label {
                            net,
                            at: None,
                            side: None,
                            within: Some(within),
                        }
                    }
                    _ => return Err(usage(text, form)),
                }
            }
            "idiom" => {
                let (x, t) = last(1)?;
                let kind = match t[0].as_str() {
                    "none" => IdiomChoice::None,
                    k => IdiomChoice::Kind(
                        IdiomKind::ALL
                            .into_iter()
                            .find(|i| i.as_str() == k)
                            .ok_or_else(|| {
                                usage(
                                    text,
                                    &format!(
                                        "{form}, KIND one of {}",
                                        IdiomKind::ALL.map(|i| i.as_str()).join(", ")
                                    ),
                                )
                            })?,
                    ),
                };
                Instruction::Idiom {
                    parts: many(x)?,
                    kind,
                }
            }
            "shift" => {
                let alone = rest.last().is_some_and(|w| w == "alone");
                let (x, t) = last(2 + usize::from(alone))?;
                let steps: u16 = shift_steps(&t[1])
                    .map_err(|e| e.with("instruction", text))?
                    .filter(|n| (1..=40).contains(n))
                    .ok_or_else(|| usage(text, &format!("{form}, STEPS 1 to 40")))?;
                Instruction::Shift {
                    parts: many(x)?,
                    side: side(&t[0])?,
                    steps,
                    alone,
                }
            }
            "flow" => {
                let (x, t) = last(1)?;
                if t[0] != "reversed" {
                    return Err(usage(text, form));
                }
                Instruction::Flow { parts: many(x)? }
            }
            _ => return Err(usage(text, form)),
        }))
    }
}

/// Whether an instruction names `key` (a part key or a component's).
pub fn names(i: &Instruction, key: &str) -> bool {
    i.subjects().iter().any(|s| {
        let s = s.split_once('/').map_or(*s, |(k, _)| k);
        s == key || s.starts_with(&format!("{key}:")) || key.starts_with(&format!("{s}:"))
    })
}

/// What `of` stands for, for messages.
pub fn of_text(of: &Of) -> String {
    match of {
        Of::Unit { component, unit } => format!("{component}:{unit}"),
        Of::Instance(i) => format!("instance:{i}"),
        Of::Port(p) => format!("port:{p}"),
        Of::Harness(h) => format!("harness:{h}#1"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_takes_whole_steps_as_a_length() {
        assert_eq!(shift_steps("4").unwrap(), Some(4));
        assert_eq!(shift_steps("10.16mm").unwrap(), Some(8));
        assert_eq!(shift_steps("1.27 mm").unwrap(), Some(1));
        assert_eq!(shift_steps("100mil").unwrap(), Some(2));
        assert_eq!(shift_steps("four").unwrap(), None);
    }

    #[test]
    fn shift_refuses_a_part_step_naming_the_nearest_two() {
        let e = shift_steps("11mm").unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert!(
            e.message.contains("10.16mm") && e.message.contains("11.43mm"),
            "{}",
            e.message
        );
        assert!(e.message.contains("1.27 mm"), "{}", e.message);
    }

    #[test]
    fn words_keep_quoted_spaces() {
        assert_eq!(
            words("sheet U1 \"Power in\"").unwrap(),
            ["sheet", "U1", "Power in"]
        );
        assert!(words("sheet \"x").is_err());
        assert_eq!(words("  a  b ").unwrap(), ["a", "b"]);
    }

    /// A part with both `Q` and `~{Q}` (a 74HC74's outputs): each names
    /// its own pin, and the markup-free name is only a fallback (plan 18.A).
    #[test]
    fn complementary_pins_each_name_their_own() {
        let (_dir, p) = crate::netlist::tests::project(&[]);
        let b = p
            .conn
            .block(&crate::id::Id::parse("top", "b").unwrap())
            .unwrap();
        let mut built = crate::schem::build(&p, b).unwrap();
        let i = built
            .input
            .parts
            .iter()
            .position(|x| x.pins.len() >= 2 && !x.key.contains(':') && !x.refdes.is_empty())
            .expect("a part with two pins");
        let part = &mut built.input.parts[i];
        part.pins[0].name = "Q".into();
        part.pins[1].name = "~{Q}".into();
        let (refdes, key) = (part.refdes.clone(), part.key.clone());
        let (a, z) = (part.pins[0].number.clone(), part.pins[1].number.clone());
        let names = Names {
            p: &p,
            b,
            built: &built,
        };
        assert_eq!(
            names.pin(&format!("{refdes}.Q")).unwrap(),
            format!("{key}/{a}")
        );
        assert_eq!(
            names.pin(&format!("{refdes}.~{{Q}}")).unwrap(),
            format!("{key}/{z}")
        );
        // With only the overlined one, the plain name still finds it.
        built.input.parts[i].pins[0].name = "D".into();
        let names = Names {
            p: &p,
            b,
            built: &built,
        };
        assert_eq!(
            names.pin(&format!("{refdes}.Q")).unwrap(),
            format!("{key}/{z}")
        );
        assert_eq!(
            names.pin(&format!("{refdes}.~{{D}}")).unwrap(),
            format!("{key}/{a}")
        );
    }

    #[test]
    fn notes_read_on_regions_and_sheets_and_write_back() {
        let (dir, _) = crate::netlist::tests::project(&[]);
        let mut session = crate::session::Session::open(&dir.path().join("board")).unwrap();
        crate::schemcmd::layout(&mut session, None, None, None, false, None, None).unwrap();
        session.reload().unwrap();
        let p = session.project();
        let b = p
            .conn
            .block(&crate::id::Id::parse("top", "b").unwrap())
            .unwrap();
        let built = crate::schem::build(p, b).unwrap();
        let names = Names {
            p,
            b,
            built: &built,
        };
        let l = match &b.layout {
            Some(Ok(l)) => l.clone(),
            _ => panic!("laid out"),
        };
        let (rid, region) = l.regions.iter().next().expect("a region");
        let sid = l.sheets.keys().next().unwrap().clone();
        let quoted = format!("note {} \"Fused at 2 A\"", Names::quote(&region.title));
        let Said::Do(i) = names.read(&quoted).unwrap() else {
            panic!("an instruction")
        };
        assert_eq!(
            i,
            Instruction::Note {
                on: format!("region:{rid}"),
                text: "Fused at 2 A".into()
            }
        );
        assert_eq!(names.text(&i), quoted);
        // On a sheet, its words unquoted.
        let Said::Do(i) = names.read(&format!("note {sid} Rev {{rev}}")).unwrap() else {
            panic!("an instruction")
        };
        assert_eq!(
            i,
            Instruction::Note {
                on: sid.clone(),
                text: "Rev {rev}".into()
            }
        );
        assert_eq!(names.text(&i), format!("note {sid} \"Rev {{rev}}\""));
        // Too long (#1476), or empty: refused.
        let long = "x".repeat(121);
        let e = names.read(&format!("note {sid} {long}")).unwrap_err();
        assert_eq!(e.code, Code::NoteTooLong, "{}", e.message);
        assert_eq!(
            (&e.details["limit"], &e.details["length"]),
            (&serde_json::json!(120), &serde_json::json!(121))
        );
        crate::error::details::check(&e);
        assert_eq!(
            names.read(&format!("note {sid}")).unwrap_err().code,
            Code::InvalidParam
        );
    }

    #[test]
    fn a_bus_is_named_by_its_name_or_bus_name() {
        use serde_json::json;
        let (_dir, p) = crate::netlist::tests::project(&[
            (
                "blocks/top/block.json",
                json!({"format": 1, "kind": crate::conn::BLOCK_KIND, "name": "Top",
                    "buses": {"b1": {"name": "D", "nets": ["sda", "scl"]},
                              "b2": {"name": "SDA", "nets": ["sda"]}}}),
            ),
            (
                "blocks/top/nets/scl.json",
                json!({"format": 1, "kind": crate::conn::NET_KIND, "name": "SCL"}),
            ),
        ]);
        let b = p
            .conn
            .block(&crate::id::Id::parse("top", "b").unwrap())
            .unwrap();
        let built = crate::schem::build(&p, b).unwrap();
        let names = Names {
            p: &p,
            b,
            built: &built,
        };
        let read = |t: &str| match names.read(t) {
            Ok(Said::Do(i)) => i,
            other => panic!("{t}: {other:?}"),
        };
        let bus = |key: &str, style| Instruction::Net {
            net: key.into(),
            style,
            bus: None,
            force: false,
        };
        assert_eq!(read("net D bus"), bus("bus:b1", NetStyle::Bus));
        assert_eq!(read("net bus:D label"), bus("bus:b1", NetStyle::Label));
        // A net and a bus of one name: the net, and the bus as bus:NAME.
        assert_eq!(read("net SDA label"), bus("sda", NetStyle::Label));
        assert_eq!(read("net bus:SDA bus"), bus("bus:b2", NetStyle::Bus));
        let e = names.read("net SDA bus").unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert!(
            e.message.contains("only a bus is drawn as one"),
            "{}",
            e.message
        );
        // Written back as read.
        assert_eq!(names.text(&bus("bus:b1", NetStyle::Bus)), "net D bus");
        assert_eq!(names.text(&bus("bus:b2", NetStyle::Bus)), "net bus:SDA bus");
    }

    /// `label N at PIN [side]`, `label N in REGION|SHEET`, and `net N
    /// grouped` (or its long form) read and write back (plan 18.B).
    #[test]
    fn labels_and_grouped_nets_read_and_write() {
        let (_dir, p) = crate::netlist::tests::project(&[]);
        let b = p
            .conn
            .block(&crate::id::Id::parse("top", "b").unwrap())
            .unwrap();
        let built = crate::schem::build(&p, b).unwrap();
        let names = Names {
            p: &p,
            b,
            built: &built,
        };
        let read = |t: &str| match names.read(t) {
            Ok(Said::Do(i)) => i,
            other => panic!("{t}: {other:?}"),
        };
        // A net with a pin, and that pin.
        let input = &built.input;
        let (n, part, pin) = input
            .parts
            .iter()
            .filter(|x| !x.key.contains(':') && !x.refdes.is_empty())
            .find_map(|x| {
                x.pins
                    .iter()
                    .find_map(|q| q.net.map(|n| (n, x.key.clone(), q.number.clone())))
            })
            .expect("a part's pin on a net");
        let key = input.nets[n].key.clone();
        let name = names.net_text(&key);
        let at = Instruction::Label {
            net: key.clone(),
            at: Some(format!("{part}/{pin}")),
            side: Some(Side::Left),
            within: None,
        };
        let said = names.text(&at);
        assert!(
            said.starts_with("label ") && said.ends_with(" left"),
            "{said}"
        );
        assert_eq!(read(&said), at);
        let within = read(&format!("label {} in s1", Names::quote(&name)));
        assert_eq!(
            within,
            Instruction::Label {
                net: key.clone(),
                at: None,
                side: None,
                within: Some("s1".into())
            }
        );
        assert_eq!(
            names.text(&within),
            format!("label {} in s1", Names::quote(&name))
        );
        let g = Instruction::Net {
            net: key.clone(),
            style: NetStyle::Grouped,
            bus: None,
            force: false,
        };
        let q = Names::quote(&name);
        assert_eq!(read(&format!("net {q} grouped")), g);
        assert_eq!(
            read(&format!("net {q} wire within regions, label between")),
            g
        );
        assert_eq!(names.text(&g), format!("net {q} grouped"));
        // An unknown word, or no pin: usage.
        assert!(names.read(&format!("label {q} beside {part}")).is_err());
        assert!(names.read(&format!("label {q} at")).is_err());
    }
}
