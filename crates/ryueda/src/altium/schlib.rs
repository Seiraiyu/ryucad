//! `.SchLib`: Altium's schematic libraries, read and mapped onto
//! ryueda's symbols and library components' properties.
//!
//! The container (AltiumSharp `SchLibReader.cs` 146–184, 217–257,
//! 483–491; observed): a `FileHeader` text record listing the components
//! (`CompCount`, `LibRef<i>`, `Comp<i>Alias<j>`) and fonts, an optional
//! `SectionKeys` (a LibReference's storage when its name doesn't fit 31
//! units), and a storage per component holding `Data` (its records,
//! record 0 the component) and pin side streams (`PinFrac` …;
//! `SchPinSideStreams.cs` 36–200). Pins are binary records
//! (`SchLibReader.cs` 680–748), every other record text (python-altium
//! `format.md` 199–762).
//!
//! Measured on raphaelchang's `ICs-LevelShifters.SchLib`: a pin's
//! location is its body end, and its connection point that plus its
//! length along its orientation.

use super::records::{self, Cursor, Props, Text};
use super::units::{self, Rounding};
use super::{Bad, inflate, stream};
use crate::id::Id;
use crate::symbol::{Fill, Graphic, Pin, PinShape, PinType, Side, Symbol};
use std::collections::{BTreeMap, BTreeSet};

/// A component's record: a text record's properties, or a binary pin.
#[derive(Clone, Debug, PartialEq)]
pub enum Rec {
    Props(Props),
    Pin(BinPin),
}

/// One component of a library, as read.
#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    pub lib_ref: String,
    pub storage: String,
    pub records: Vec<Rec>,
    /// `PinFrac` per pin (its index among the component's pins).
    pub frac: BTreeMap<usize, [i32; 3]>,
    /// Other names the component goes by (`Comp<i>Alias<j>`).
    pub aliases: Vec<String>,
}

/// A schematic library, read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SchLib {
    pub components: Vec<Component>,
    /// Font sizes in points, by font ID (`FontIdCount`, `Size<i>`).
    pub fonts: BTreeMap<i64, i64>,
    pub text: Text,
}

/// The binary pin record (AltiumSharp `SchLibReader.cs` 680–748).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinPin {
    pub owner_part: i16,
    pub display_mode: u8,
    pub inner_edge: u8,
    pub outer_edge: u8,
    pub inside: u8,
    pub outside: u8,
    pub electrical: u8,
    pub conglomerate: u8,
    pub length: i16,
    pub x: i16,
    pub y: i16,
    pub name: String,
    pub designator: String,
}

/// A pin record from its payload (flag 1).
pub fn bin_pin(stream: &str, at: usize, bytes: &[u8]) -> Result<BinPin, Bad> {
    let mut c = Cursor::new(stream, bytes, at + 4);
    let kind = c.i32()?;
    if kind != 2 {
        return Err(c.bad(format!("a binary record of type {kind}, not a pin")));
    }
    c.u8()?;
    let owner_part = c.i16()?;
    let display_mode = c.u8()?;
    let inner_edge = c.u8()?;
    let outer_edge = c.u8()?;
    let inside = c.u8()?;
    let outside = c.u8()?;
    let _description = c.pstr()?;
    let _formal = c.u8()?;
    let electrical = c.u8()?;
    let conglomerate = c.u8()?;
    let length = c.i16()?;
    let x = c.i16()?;
    let y = c.i16()?;
    let _colour = c.i32()?;
    let name = c.pstr()?;
    let designator = c.pstr()?;
    Ok(BinPin {
        owner_part,
        display_mode,
        inner_edge,
        outer_edge,
        inside,
        outside,
        electrical,
        conglomerate,
        length,
        x,
        y,
        name,
        designator,
    })
}

/// Altium's overline (a backslash after each overlined character) as
/// KiCad's `~{…}`, which ryueda keeps as written (python-altium
/// `altium.py` 1580–1605).
pub fn overline(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let over = |i: usize| chars.get(i + 1) == Some(&'\\') && chars[i] != '\\';
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if over(i) {
            out.push_str("~{");
            while i < chars.len() && over(i) {
                out.push(chars[i]);
                i += 2;
            }
            out.push('}');
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// Electrical type (AltiumSharp `Models/Sch/SchPin.cs` 8–17; python-altium
/// `format.md` 247–256).
pub(crate) fn pin_type(e: u8) -> PinType {
    match e {
        0 => PinType::Input,
        1 => PinType::Bidirectional,
        2 => PinType::Output,
        3 => PinType::OpenCollector,
        4 => PinType::Passive,
        5 => PinType::TriState,
        6 => PinType::OpenEmitter,
        7 => PinType::PowerIn,
        _ => PinType::Unspecified,
    }
}

impl BinPin {
    /// The pin, numbered by its designator, with its `PinFrac` fractions
    /// and the shape its edge symbols give; `ignored` gains what has no
    /// place.
    pub fn pin(
        &self,
        frac: Option<[i32; 3]>,
        r: &mut Rounding,
        ignored: &mut BTreeSet<String>,
    ) -> (String, Pin) {
        // python-altium `format.md` 258–263: bits 0–1 the orientation.
        let (dx, dy, side) = match self.conglomerate & 3 {
            0 => (1, 0, Side::Right),
            1 => (0, 1, Side::Up),
            2 => (-1, 0, Side::Left),
            _ => (0, -1, Side::Down),
        };
        let [fx, fy, fl] = frac.unwrap_or([0; 3]);
        let x = units::sch(i64::from(self.x), i64::from(fx), r);
        let y = units::sch(i64::from(self.y), i64::from(fy), r);
        let len = units::sch(i64::from(self.length), i64::from(fl), r);
        // python-altium `format.md` 240–246: outer edge 1 a dot, inner
        // edge 3 a clock.
        let shape = match (self.outer_edge, self.inner_edge) {
            (1, 3) => PinShape::InvertedClock,
            (1, 0) => PinShape::Inverted,
            (0, 3) => PinShape::Clock,
            (0, 0) => PinShape::Line,
            _ => {
                ignored.insert("pin.symbol".into());
                PinShape::Line
            }
        };
        if self.inside != 0 || self.outside != 0 {
            ignored.insert("pin.symbol".into());
        }
        if self.conglomerate & 0x04 != 0 {
            ignored.insert("pin.hidden".into());
        }
        (
            self.designator.clone(),
            Pin {
                name: overline(&self.name),
                ty: pin_type(self.electrical),
                unit: None,
                at: [x + dx * len, y + dy * len],
                side,
                length_nm: len,
                shape,
                alternates: Vec::new(),
            },
        )
    }
}

/// A text record framed as `records` frames it: the payload and a NUL.
#[cfg(test)]
pub(crate) fn text_record(b: &[u8]) -> Vec<u8> {
    let mut out = ((b.len() + 1) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(b);
    out.push(0);
    out
}

/// `PinFrac`'s entries: per pin (named by its index) a zlib of three i32.
fn pin_frac(name: &str, s: &[u8]) -> Result<BTreeMap<usize, [i32; 3]>, Bad> {
    let mut out = BTreeMap::new();
    for rec in records::records(name, s)?.iter().filter(|r| r.binary) {
        let mut c = Cursor::new(name, rec.bytes, rec.at + 4);
        if c.u8()? != 0xD0 {
            return Err(c.bad("a pin side entry that doesn't start with 0xD0"));
        }
        let pin = c.pstr()?;
        let n = c.u32()? as usize;
        let z = c.take(n)?;
        let raw = inflate(name, z, 64)?;
        if raw.len() < 12 {
            return Err(c.bad("a PinFrac entry shorter than three integers"));
        }
        let i = |k: usize| i32::from_le_bytes([raw[k], raw[k + 1], raw[k + 2], raw[k + 3]]);
        if let Ok(p) = pin.trim().parse::<usize>() {
            out.insert(p, [i(0), i(4), i(8)]);
        }
    }
    Ok(out)
}

/// A LibReference's storage when `SectionKeys` doesn't name it: cut to 31
/// UTF-16 units, with `_` for `/` (AltiumSharp `SchLibReader.cs` 483–491)
/// and for the other characters Windows refuses in a file name (`*`
/// observed: krgouveia's `*MODEL_DIPOLE` is stored as `_MODEL_DIPOLE`).
pub fn storage_name(lib_ref: &str) -> String {
    let mut out = String::new();
    let mut units = 0;
    for c in lib_ref.chars() {
        let n = c.len_utf16();
        if units + n > 31 {
            break;
        }
        units += n;
        out.push(if "\\/:*?\"<>|".contains(c) { '_' } else { c });
    }
    out
}

/// A `.SchLib` from its bytes.
pub fn read(bytes: &[u8]) -> Result<SchLib, Bad> {
    let c = ryu_cfb::Cfb::parse(bytes).map_err(|e| super::cfb_bad(&e, ""))?;
    let mut text = Text::default();
    let head = stream(&c, "FileHeader")?;
    let recs = records::records("FileHeader", &head)?;
    let Some(first) = recs.first().filter(|r| !r.binary) else {
        return Err(Bad::new(
            "FileHeader",
            0,
            "not_compound",
            "not a schematic library: no header record",
        ));
    };
    let h = records::props("FileHeader", first.at, first.bytes, &mut text)?;
    if !h
        .get("HEADER")
        .is_some_and(|v| v.starts_with("Protel for Windows - Schematic Library"))
    {
        return Err(Bad::new(
            "FileHeader",
            0,
            "not_compound",
            "not a schematic library: its header",
        ));
    }
    let mut fonts = BTreeMap::new();
    for i in 1..=h.int("FontIdCount").clamp(0, 10_000) {
        fonts.insert(i, h.int(&format!("Size{i}")));
    }
    let mut keys: BTreeMap<String, String> = BTreeMap::new();
    if c.find("SectionKeys").is_some() {
        let s = stream(&c, "SectionKeys")?;
        for r in records::records("SectionKeys", &s)?
            .iter()
            .filter(|r| !r.binary)
        {
            let p = records::props("SectionKeys", r.at, r.bytes, &mut text)?;
            for i in 0..p.int("KeyCount").clamp(0, 100_000) {
                if let (Some(l), Some(k)) = (
                    p.get(&format!("LibRef{i}")),
                    p.get(&format!("SectionKey{i}")),
                ) {
                    keys.insert(l.to_owned(), k.to_owned());
                }
            }
        }
    }
    let mut components = Vec::new();
    for i in 0..h.int("CompCount").clamp(0, 1_000_000) {
        let Some(lib_ref) = h.get(&format!("LibRef{i}")).map(str::to_owned) else {
            continue;
        };
        let storage = keys
            .get(&lib_ref)
            .cloned()
            .unwrap_or_else(|| storage_name(&lib_ref));
        let data_name = format!("{storage}/Data");
        let data = stream(&c, &data_name)?;
        let mut recs = Vec::new();
        for r in records::records(&data_name, &data)? {
            recs.push(if r.binary {
                Rec::Pin(bin_pin(&data_name, r.at, r.bytes)?)
            } else {
                Rec::Props(records::props(&data_name, r.at, r.bytes, &mut text)?)
            });
        }
        let frac_name = format!("{storage}/PinFrac");
        let frac = if c.find(&frac_name).is_some() {
            pin_frac(&frac_name, &stream(&c, &frac_name)?)?
        } else {
            BTreeMap::new()
        };
        let aliases = (0..h.int(&format!("AliasCount{i}")).clamp(0, 10_000))
            .filter_map(|j| h.get(&format!("Comp{i}Alias{j}")).map(str::to_owned))
            .collect();
        components.push(Component {
            lib_ref,
            storage,
            records: recs,
            frac,
            aliases,
        });
    }
    Ok(SchLib {
        components,
        fonts,
        text,
    })
}

/// What a component's mapping dropped or couldn't place, for the notes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dropped {
    /// Graphics with no place, by kind.
    pub graphics: BTreeMap<&'static str, usize>,
    /// Records of an alternate display mode.
    pub display_modes: usize,
    /// Fields with no place (`pin.hidden` …).
    pub ignored: BTreeSet<String>,
    /// `SIM` and `SI` models, by their names (ryueda 22.C: said, not
    /// counted).
    pub sim: Vec<String>,
}

/// A component mapped: its symbol, prefix, properties as stage 0's
/// `component` takes them, and its footprints by name.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    pub symbol: Symbol,
    pub prefix: String,
    pub props: Vec<(String, String)>,
    /// `PCBLIB` implementations, the current one first, each with its pin
    /// to pads map (record 47) when it has one.
    pub footprints: Vec<(String, BTreeMap<String, Vec<String>>)>,
    pub dropped: Dropped,
}

/// A point of a text record: `<key>.X`/`.Y` with their `_FRAC`s.
fn point(p: &Props, key: &str, r: &mut Rounding) -> [i64; 2] {
    let at = |axis: &str, r: &mut Rounding| {
        units::sch(
            p.int(&format!("{key}.{axis}")),
            p.int(&format!("{key}.{axis}_FRAC")),
            r,
        )
    };
    [at("X", r), at("Y", r)]
}

/// A length key with its `_FRAC`.
fn length(p: &Props, key: &str, r: &mut Rounding) -> i64 {
    units::sch(p.int(key), p.int(&format!("{key}_FRAC")), r)
}

/// `centre + radius·(cos θ, sin θ)`, θ in millidegrees, through
/// `ryu_math` (the same bits everywhere).
fn on_circle(c: [i64; 2], radius: i64, mdeg: i64) -> [i64; 2] {
    let t = (mdeg as f64) / 1000.0 * std::f64::consts::PI / 180.0;
    let (s, k) = (ryu_math::sin(t), ryu_math::cos(t));
    [
        c[0] + (radius as f64 * k).round_ties_even() as i64,
        c[1] + (radius as f64 * s).round_ties_even() as i64,
    ]
}

/// An arc from `start` to `end` degrees, counterclockwise; a whole turn
/// a circle.
fn arc(
    c: [i64; 2],
    radius: i64,
    start: f64,
    end: f64,
    unit: Option<u32>,
    r: &mut Rounding,
) -> Graphic {
    let s = units::mdeg(start, r);
    let mut e = units::mdeg(end, r);
    if e == s {
        return Graphic::Circle {
            center: c,
            radius_nm: radius,
            fill: Fill::None,
            unit,
        };
    }
    if e < s {
        e += 360_000;
    }
    Graphic::Arc {
        start: on_circle(c, radius, s),
        mid: on_circle(c, radius, (s + e) / 2),
        end: on_circle(c, radius, e),
        fill: Fill::None,
        unit,
    }
}

/// A polyline's points: `LocationCount`, `X<n>`, `Y<n>` from 1.
fn points(p: &Props, r: &mut Rounding) -> Vec<[i64; 2]> {
    (1..=p.int("LocationCount").clamp(0, 100_000))
        .map(|n| {
            [
                units::sch(p.int(&format!("X{n}")), p.int(&format!("X{n}_FRAC")), r),
                units::sch(p.int(&format!("Y{n}")), p.int(&format!("Y{n}_FRAC")), r),
            ]
        })
        .collect()
}

/// A component's symbol, properties and footprint links (records 1, 2,
/// 4–14, 34, 41, 44–48; python-altium `format.md` 199–762). A pin number
/// repeated is the component's refusal.
pub fn symbol_of(
    c: &Component,
    fonts: &BTreeMap<i64, i64>,
    r: &mut Rounding,
) -> Result<Drawn, crate::error::Error> {
    let props_of = |i: usize| match c.records.get(i) {
        Some(Rec::Props(p)) => Some(p),
        _ => None,
    };
    let head = props_of(0).ok_or_else(|| {
        crate::error::Error::new(
            crate::error::Code::ImportUnreadable,
            format!("{}: its first record isn't the component", c.lib_ref),
        )
        .with("stream", format!("{}/Data", c.storage))
        .with("reason", "record")
    })?;
    let units = u32::try_from(head.int("PartCount") - 1)
        .unwrap_or(1)
        .clamp(1, 1_000);
    let unit_of = |part: i64| -> Option<u32> {
        (units > 1 && part > 0).then(|| u32::try_from(part).unwrap_or(u32::MAX))
    };
    let mut dropped = Dropped::default();
    let mut pins: BTreeMap<String, Pin> = BTreeMap::new();
    let mut repeated = Vec::new();
    let mut graphics: BTreeMap<Id, Graphic> = BTreeMap::new();
    let add = |g: Graphic, graphics: &mut BTreeMap<Id, Graphic>| {
        let id = Id::parse(&format!("g{}", graphics.len() + 1), "graphic").expect("g<n> is an ID");
        graphics.insert(id, g);
    };
    let mut designator = String::new();
    let mut params: Vec<(String, String)> = Vec::new();
    let mut footprints: Vec<(String, BTreeMap<String, Vec<String>>, bool)> = Vec::new();
    let mut pin_index = 0usize;
    for rec in c.records.iter().skip(1) {
        let p = match rec {
            Rec::Pin(bp) => {
                let i = pin_index;
                pin_index += 1;
                if bp.display_mode != 0 {
                    dropped.display_modes += 1;
                    continue;
                }
                let (n, mut pin) = bp.pin(c.frac.get(&i).copied(), r, &mut dropped.ignored);
                pin.unit = unit_of(i64::from(bp.owner_part));
                if pins.insert(n.clone(), pin).is_some() {
                    repeated.push(n);
                }
                continue;
            }
            Rec::Props(p) => p,
        };
        let kind = p.int("RECORD");
        let graphic_kind = matches!(kind, 3..=14 | 28 | 30);
        if graphic_kind && p.int("OwnerPartDisplayMode") != 0 {
            dropped.display_modes += 1;
            continue;
        }
        let unit = unit_of(p.int("OwnerPartId"));
        let fill = if p.yes("IsSolid") {
            Fill::Body
        } else {
            Fill::None
        };
        match kind {
            14 | 10 => {
                if kind == 10 {
                    dropped.ignored.insert("rounded_rectangle.corner".into());
                }
                add(
                    Graphic::Rect {
                        start: point(p, "Location", r),
                        end: point(p, "Corner", r),
                        fill,
                        unit,
                    },
                    &mut graphics,
                );
            }
            13 => add(
                Graphic::Polyline {
                    points: vec![point(p, "Location", r), point(p, "Corner", r)],
                    fill: Fill::None,
                    unit,
                },
                &mut graphics,
            ),
            6 | 7 => {
                let mut pts = points(p, r);
                if pts.len() < 2 {
                    *dropped.graphics.entry("polyline").or_default() += 1;
                    continue;
                }
                let fill = if kind == 7 {
                    pts.push(pts[0]);
                    fill
                } else {
                    Fill::None
                };
                add(
                    Graphic::Polyline {
                        points: pts,
                        fill,
                        unit,
                    },
                    &mut graphics,
                );
            }
            5 => {
                let pts = points(p, r);
                if pts.len() < 4 || !(pts.len() - 1).is_multiple_of(3) {
                    *dropped.graphics.entry("bezier").or_default() += 1;
                    continue;
                }
                for k in (0..pts.len() - 1).step_by(3) {
                    add(
                        Graphic::Bezier {
                            points: [pts[k], pts[k + 1], pts[k + 2], pts[k + 3]],
                            fill: Fill::None,
                            unit,
                        },
                        &mut graphics,
                    );
                }
            }
            12 | 11 => {
                let radius = length(p, "Radius", r);
                if kind == 11 && length(p, "SecondaryRadius", r) != radius {
                    *dropped.graphics.entry("elliptical_arc").or_default() += 1;
                    continue;
                }
                let g = arc(
                    point(p, "Location", r),
                    radius,
                    p.real("StartAngle"),
                    p.real("EndAngle"),
                    unit,
                    r,
                );
                add(g, &mut graphics);
            }
            8 => {
                let radius = length(p, "Radius", r);
                if length(p, "SecondaryRadius", r) != radius {
                    *dropped.graphics.entry("ellipse").or_default() += 1;
                    continue;
                }
                add(
                    Graphic::Circle {
                        center: point(p, "Location", r),
                        radius_nm: radius,
                        fill,
                        unit,
                    },
                    &mut graphics,
                );
            }
            4 => {
                let text = p.get("Text").unwrap_or("").to_owned();
                if text.is_empty() {
                    continue;
                }
                // Points as nanometres: 1/72 in is 352,777.8 nm.
                let pts = fonts
                    .get(&p.int("FontID"))
                    .copied()
                    .filter(|&s| s > 0)
                    .unwrap_or(10);
                add(
                    Graphic::Text {
                        text,
                        at: point(p, "Location", r),
                        size_nm: pts * 25_400_000 / 72,
                        rotation_mdeg: (p.int("Orientation").rem_euclid(4)) * 90_000,
                        unit,
                    },
                    &mut graphics,
                );
            }
            9 => *dropped.graphics.entry("pie").or_default() += 1,
            3 => *dropped.graphics.entry("ieee_symbol").or_default() += 1,
            28 => *dropped.graphics.entry("text_frame").or_default() += 1,
            30 => *dropped.graphics.entry("image").or_default() += 1,
            34 => designator = p.get("Text").unwrap_or("").to_owned(),
            41 => {
                if let (Some(n), Some(t)) = (p.get("Name"), p.get("Text")) {
                    params.push((n.to_owned(), t.to_owned()));
                }
            }
            45 => match p.get("ModelType").map(str::to_ascii_uppercase).as_deref() {
                Some("PCBLIB") => {
                    if let Some(name) = p.get("ModelName").filter(|n| !n.is_empty()) {
                        footprints.push((name.to_owned(), BTreeMap::new(), p.yes("IsCurrent")));
                    }
                }
                Some("SIM" | "SI") => dropped
                    .sim
                    .push(p.get("ModelName").unwrap_or_default().to_owned()),
                _ => {}
            },
            47 => {
                if let (Some(last), Some(pin)) = (footprints.last_mut(), p.get("DesIntf")) {
                    let pads: Vec<String> = (0..p.int("DesImpCount").clamp(0, 1_000))
                        .filter_map(|k| p.get(&format!("DesImp{k}")).map(str::to_owned))
                        .collect();
                    if !pads.is_empty() {
                        last.1.insert(pin.to_owned(), pads);
                    }
                }
            }
            _ => {}
        }
    }
    if !repeated.is_empty() {
        repeated.sort();
        repeated.dedup();
        return Err(crate::error::Error::new(
            crate::error::Code::LibraryPinInvalid,
            format!(
                "{}: pins {} appear more than once",
                c.lib_ref,
                repeated.join(", ")
            ),
        )
        .with("pins", &repeated));
    }
    // The current footprint first, the rest as written.
    footprints.sort_by_key(|f| !f.2);
    let description = head.get("ComponentDescription").unwrap_or("").to_owned();
    let param = |n: &str| {
        params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(n))
            .map(|(_, v)| v.clone())
    };
    let value = param("Value").or_else(|| {
        let comment = param("Comment")?;
        match comment.strip_prefix('=') {
            Some(name) => param(name),
            None => Some(comment),
        }
    });
    let mut props = vec![("Reference".to_owned(), designator.clone())];
    if !description.is_empty() {
        props.push(("Description".into(), description.clone()));
    }
    if let Some(v) = value.filter(|v| !v.is_empty())
        && param("Value").is_none()
    {
        props.push(("Value".into(), v));
    }
    props.extend(params.iter().cloned());
    let prefix = match crate::kicad::import::prefix_letters(&designator) {
        l if l.is_empty() => "U".to_owned(),
        l => l,
    };
    let class = crate::standards::Class::classify(&prefix, &description);
    Ok(Drawn {
        symbol: Symbol {
            name: c.lib_ref.clone(),
            units,
            class,
            pins,
            graphics,
        },
        prefix,
        props,
        footprints: footprints.into_iter().map(|(n, m, _)| (n, m)).collect(),
        dropped,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A binary pin record's payload, framed (flag 1).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pin_record(
        part: i16,
        electrical: u8,
        cong: u8,
        len: i16,
        x: i16,
        y: i16,
        name: &str,
        num: &str,
    ) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&2i32.to_le_bytes());
        b.push(0);
        b.extend_from_slice(&part.to_le_bytes());
        b.extend_from_slice(&[0, 0, 0, 0, 0]);
        b.push(0); // description
        b.push(1); // formal type
        b.push(electrical);
        b.push(cong);
        b.extend_from_slice(&len.to_le_bytes());
        b.extend_from_slice(&x.to_le_bytes());
        b.extend_from_slice(&y.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        for s in [name, num, "", "|&|", ""] {
            b.push(s.len() as u8);
            b.extend_from_slice(s.as_bytes());
        }
        let mut out = ((b.len() as u32) | 0x0100_0000).to_le_bytes().to_vec();
        out.extend_from_slice(&b);
        out
    }

    #[test]
    fn a_binary_pin_is_its_body_end_plus_its_length() {
        // The VCC pin of ICs-LevelShifters.SchLib, as its bytes are.
        let bytes = [
            2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 7, 0x3a, 30, 0, 0, 0, 0xec, 0xff, 0, 0, 0, 0,
            3, b'V', b'C', b'C', 1, b'7', 0, 3, b'|', b'&', b'|', 0,
        ];
        let p = bin_pin("C/Data", 0, &bytes).unwrap();
        let mut r = Rounding::default();
        let (n, pin) = p.pin(None, &mut r, &mut BTreeSet::new());
        assert_eq!(n, "7");
        assert_eq!(pin.name, "VCC");
        assert_eq!(pin.ty, PinType::PowerIn);
        assert_eq!(pin.side, Side::Left, "orientation 2: 180°");
        assert_eq!(
            pin.at,
            [-30 * 254_000, -20 * 254_000],
            "body end (0, -20) plus 30 to the left"
        );
        assert_eq!(pin.length_nm, 30 * 254_000);
        assert_eq!(r.count, 0);
    }

    #[test]
    fn overlines_become_kicads_spelling() {
        assert_eq!(overline(r"T\H\R\E\E\-\S\T\A\T\E\"), "~{THREE-STATE}");
        assert_eq!(overline(r"C\S\ A"), "~{CS} A");
        assert_eq!(overline("PLAIN"), "PLAIN");
    }

    #[test]
    fn long_names_are_cut_to_31_units_with_slashes_as_underscores() {
        assert_eq!(storage_name("A/B"), "A_B");
        assert_eq!(storage_name("*MODEL_DIPOLE"), "_MODEL_DIPOLE");
        assert_eq!(storage_name(&"x".repeat(40)).len(), 31);
    }

    fn library(data: Vec<u8>, extra: &[(&str, Vec<u8>)]) -> SchLib {
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream(
            "FileHeader",
            &text_record(b"|HEADER=Protel for Windows - Schematic Library Editor Binary File Version 5.0|FontIdCount=1|Size1=10|CompCount=1|LibRef0=A VERY LONG COMPONENT NAME OVER 31 CHARS|PartCount0=3|AliasCount0=1|Comp0Alias0=OTHER"),
        );
        b.stream(
            "SectionKeys",
            &text_record(
                b"|KeyCount=1|LibRef0=A VERY LONG COMPONENT NAME OVER 31 CHARS|SectionKey0=LONG",
            ),
        );
        b.stream("LONG/Data", &data);
        for (n, s) in extra {
            b.stream(n, s);
        }
        read(&b.build()).unwrap()
    }

    #[test]
    fn a_schlib_lists_its_components_and_their_records() {
        let data = [
            text_record(
                b"|RECORD=1|LibReference=A VERY LONG COMPONENT NAME OVER 31 CHARS|PartCount=3",
            ),
            text_record(b"|RECORD=34|Text=U?|Name=Designator"),
        ]
        .concat();
        let lib = library(data, &[]);
        assert_eq!(lib.components.len(), 1);
        let c = &lib.components[0];
        assert_eq!(c.storage, "LONG");
        assert_eq!(c.records.len(), 2);
        assert_eq!(c.aliases, ["OTHER"]);
        assert_eq!(lib.fonts.get(&1), Some(&10));
    }

    #[test]
    fn a_component_maps_to_a_symbol_properties_and_footprints() {
        let data = [
            text_record(b"|RECORD=1|LibReference=OPAMP|ComponentDescription=Dual op-amp|PartCount=3"),
            text_record(b"|RECORD=34|Text=U?|Name=Designator|OwnerPartId=-1"),
            text_record(b"|RECORD=41|Name=Comment|Text=LM358|OwnerPartId=-1"),
            text_record(b"|RECORD=41|Name=Manufacturer|Text=TI|OwnerPartId=-1"),
            text_record(b"|RECORD=41|Name=Manufacturer Part Number|Text=LM358DR|OwnerPartId=-1"),
            text_record(b"|RECORD=14|OwnerPartId=1|Location.X=0|Location.Y=-40|Corner.X=40|IsSolid=T"),
            text_record(b"|RECORD=7|OwnerPartId=2|LocationCount=3|X1=0|Y1=0|X2=10|Y2=0|X3=0|Y3=10|IsSolid=T"),
            text_record(b"|RECORD=12|OwnerPartId=0|Location.X=0|Location.Y=0|Radius=10|StartAngle=0|EndAngle=90"),
            text_record(b"|RECORD=12|OwnerPartId=0|Radius=5|StartAngle=0|EndAngle=360"),
            text_record(b"|RECORD=13|Location.X=0|Location.Y=0|Corner.X=5|Corner.Y=5"),
            text_record(b"|RECORD=4|Text=X|FontID=1|Location.X=1"),
            text_record(b"|RECORD=9|Radius=5"),
            text_record(b"|RECORD=14|OwnerPartDisplayMode=1|Corner.X=5"),
            pin_record(1, 0, 2, 20, 0, -10, "IN+", "1"),
            pin_record(2, 2, 0, 20, 40, -10, "OUT", "7"),
            pin_record(0, 7, 3, 20, 20, -40, "V-", "4"),
            text_record(b"|RECORD=44|OwnerIndex=0"),
            text_record(b"|RECORD=45|ModelName=DIP-8|ModelType=PCBLIB|OwnerIndex=16"),
            text_record(b"|RECORD=45|ModelName=SOIC-8|ModelType=PCBLIB|IsCurrent=T|OwnerIndex=16"),
            text_record(b"|RECORD=47|DesIntf=4|DesImpCount=1|DesImp0=EP"),
            text_record(b"|RECORD=45|ModelName=OPAMP|ModelType=SIM|OwnerIndex=16"),
        ]
        .concat();
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream(
            "FileHeader",
            &text_record(b"|HEADER=Protel for Windows - Schematic Library Editor Binary File Version 5.0|CompCount=1|LibRef0=OPAMP"),
        );
        b.stream("OPAMP/Data", &data);
        let lib = read(&b.build()).unwrap();
        let mut r = Rounding::default();
        let d = symbol_of(&lib.components[0], &lib.fonts, &mut r).unwrap();
        assert_eq!(d.symbol.units, 2);
        assert_eq!(d.prefix, "U");
        assert_eq!(
            d.props,
            vec![
                ("Reference".to_owned(), "U?".to_owned()),
                ("Description".into(), "Dual op-amp".into()),
                ("Value".into(), "LM358".into()),
                ("Comment".into(), "LM358".into()),
                ("Manufacturer".into(), "TI".into()),
                ("Manufacturer Part Number".into(), "LM358DR".into()),
            ]
        );
        let names: Vec<&str> = d.footprints.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["SOIC-8", "DIP-8"], "the current one first");
        assert_eq!(d.footprints[0].1["4"], ["EP"]);
        assert_eq!(d.dropped.sim, vec!["OPAMP".to_owned()]);
        assert_eq!(d.dropped.display_modes, 1);
        assert_eq!(d.dropped.graphics.get("pie"), Some(&1));
        assert_eq!(d.symbol.pins["1"].unit, Some(1));
        assert_eq!(d.symbol.pins["7"].unit, Some(2));
        assert_eq!(d.symbol.pins["4"].unit, None, "OwnerPartId 0: every unit");
        assert_eq!(d.symbol.pins["4"].side, Side::Down);
        let kinds: Vec<&str> = d
            .symbol
            .graphics
            .values()
            .map(|g| match g {
                Graphic::Rect { .. } => "rect",
                Graphic::Polyline { points, .. } if points.len() == 4 => "polygon",
                Graphic::Polyline { .. } => "line",
                Graphic::Arc { .. } => "arc",
                Graphic::Circle { .. } => "circle",
                Graphic::Bezier { .. } => "bezier",
                Graphic::Text { .. } => "text",
            })
            .collect();
        assert_eq!(kinds, ["rect", "polygon", "arc", "circle", "line", "text"]);
        let arc_mid = d.symbol.graphics.values().find_map(|g| match g {
            Graphic::Arc { mid, .. } => Some(*mid),
            _ => None,
        });
        let m = (10.0 * 254_000.0 * std::f64::consts::FRAC_1_SQRT_2).round() as i64;
        assert_eq!(arc_mid, Some([m, m]));
        assert!(
            d.symbol.check().iter().all(|f| !f.is_error()),
            "{:?}",
            d.symbol.check()
        );
    }

    #[test]
    fn a_pin_number_repeated_refuses_the_component() {
        let data = [
            text_record(b"|RECORD=1|LibReference=X|PartCount=2"),
            pin_record(1, 4, 0, 10, 0, 0, "A", "1"),
            pin_record(1, 4, 0, 10, 0, 10, "B", "1"),
        ]
        .concat();
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream(
            "FileHeader",
            &text_record(b"|HEADER=Protel for Windows - Schematic Library Editor Binary File Version 5.0|CompCount=1|LibRef0=X"),
        );
        b.stream("X/Data", &data);
        let lib = read(&b.build()).unwrap();
        let e = symbol_of(&lib.components[0], &lib.fonts, &mut Rounding::default())
            .err()
            .unwrap();
        assert_eq!(e.code, crate::error::Code::LibraryPinInvalid);
    }

    #[test]
    fn pin_frac_moves_a_pin_by_its_fraction() {
        let z = miniz_oxide::deflate::compress_to_vec_zlib(
            &[
                50_000i32.to_le_bytes(),
                0i32.to_le_bytes(),
                0i32.to_le_bytes(),
            ]
            .concat(),
            6,
        );
        let mut entry = vec![0xD0, 1, b'0'];
        entry.extend_from_slice(&(z.len() as u32).to_le_bytes());
        entry.extend_from_slice(&z);
        let mut frac = text_record(b"|HEADER=PinFrac|Weight=1");
        frac.extend_from_slice(&((entry.len() as u32) | 0x0100_0000).to_le_bytes());
        frac.extend_from_slice(&entry);
        let data = [
            text_record(b"|RECORD=1|LibReference=X|PartCount=2"),
            pin_record(1, 4, 0, 10, 0, 0, "A", "1"),
        ]
        .concat();
        let lib = library(data, &[("LONG/PinFrac", frac)]);
        let c = &lib.components[0];
        assert_eq!(c.frac.get(&0), Some(&[50_000, 0, 0]));
        let d = symbol_of(c, &lib.fonts, &mut Rounding::default()).unwrap();
        // Half a 10 mil unit more to the right: (0.5 + 10) × 254,000 nm.
        assert_eq!(d.symbol.pins["1"].at, [2_667_000, 0]);
    }
}
