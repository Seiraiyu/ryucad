//! `.PcbLib`: Altium's footprint libraries, read and mapped onto
//! ryueda's footprints, with their embedded STEP models.
//!
//! The container (AltiumSharp `PcbLibReader.cs` 106–316, 549–571,
//! 890–1008; MIT): `Library/Data` lists the footprints, each footprint's
//! storage holds `Data` (its name, then primitives), `Parameters` and
//! `WideStrings`; `Library/Models` holds embedded models (321–335,
//! `Models/Pcb/PcbModel.cs` 111–187). Primitives are a u8 object id then
//! length-prefixed blocks (666–731); each block begins with a 13-byte
//! prefix (layer, flags, net, polygon, component; 1021–1033); fields are
//! read by offset (1042–1993) and bound-checked. Lengths are i32 in
//! 1/10,000 mil; layer ids are `PcbLibWriter.cs` 1676–1710's.
//!
//! A via's stack (ryueda 22.B, #1402), past its span (bytes 29, 30):
//! byte 74 its diameter stack mode (0 simple, 1 top-middle-bottom, 2
//! full), an i32 diameter per Altium copper layer id 1–32 from byte 75,
//! and a byte per layer id 1–32 from byte 209, 1 where its pad on that
//! layer was removed as unused. Confirmed on LimeSDR-USB's 2,099 vias
//! (12 layers, ids 1–11 and 32): the diameters repeat the via's own on
//! every layer at mode 0, and the flags are set only on inner layer ids,
//! on 1,401 of them. A block too short for them is a simple via.

use super::records::{Cursor, Props, Text};
use super::units::{self, Rounding};
use super::{Bad, inflate, stream};
use crate::error::{Code, Error};
use crate::footprint::{
    Corner, Drill, Field, Footprint, Graphic, Keep, Keepout, LayerPad, Margins, Mount, Pad,
    PadKind, PadShape, PadStack, Shape,
};
use crate::id::Id;
use std::collections::{BTreeMap, BTreeSet};

/// A via's copper stack (ryueda 22.B): the mode (0 simple, 1 top-mid-
/// bottom, 2 full), each Altium copper layer's diameter (index layer id
/// - 1) and whether its pad there was removed as unused.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ViaStack {
    pub mode: u8,
    pub diameters: [i32; 32],
    pub removed: [bool; 32],
}

impl ViaStack {
    /// The stack of a via block `b`, if it is long enough to hold one.
    fn of(b: &[u8]) -> ViaStack {
        if b.len() < 209 + 32 {
            return ViaStack::default();
        }
        let mut s = ViaStack {
            mode: b[74],
            ..ViaStack::default()
        };
        for k in 0..32 {
            let at = 75 + 4 * k;
            s.diameters[k] = i32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
            s.removed[k] = b[209 + k] != 0;
        }
        s
    }
}

/// The largest model inflated (design 1145: a model by 512 MiB).
pub const MODEL_LIMIT: usize = 512 << 20;

/// A primitive of a footprint, in Altium's units.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    Arc {
        layer: u8,
        c: [i32; 2],
        radius: i32,
        start: f64,
        end: f64,
        width: i32,
    },
    Pad(Box<Pad6>),
    Via {
        c: [i32; 2],
        diameter: i32,
        hole: i32,
        /// The first and last copper layers it joins (bytes 29, 30; top
        /// and bottom when the block is too short to say).
        span: [u8; 2],
        /// Its copper stack (ryueda 22.B).
        stack: ViaStack,
    },
    Track {
        layer: u8,
        a: [i32; 2],
        b: [i32; 2],
        width: i32,
    },
    Text {
        layer: u8,
        at: [i32; 2],
        height: i32,
        rotation: f64,
        stroke: i32,
        wide: i32,
        text: String,
        /// Mirrored, a comment, a designator (bytes 35, 40, 41).
        mirrored: bool,
        comment: bool,
        designator: bool,
        /// Taken into a bottom part's mirror-image frame
        /// (`board::local_prim`): `at` is then its box's upper corner, not
        /// its lower one, and `mirrored` still the board's (#1685).
        flipped: bool,
        /// The kind of font (byte 43): 0 Altium's strokes, 1 TrueType, 2 a
        /// barcode.
        font: u8,
    },
    Fill {
        layer: u8,
        a: [i32; 2],
        b: [i32; 2],
        rotation: f64,
    },
    Region {
        layer: u8,
        params: Props,
        outline: Vec<[f64; 2]>,
        holes: usize,
    },
    Body {
        layer: u8,
        params: Props,
    },
}

/// A pad's six blocks (AltiumSharp `PcbLibReader.cs` 1084–1384).
#[derive(Clone, Debug, PartialEq)]
pub struct Pad6 {
    pub name: String,
    pub layer: u8,
    pub at: [i32; 2],
    pub top: [i32; 2],
    pub mid: [i32; 2],
    pub bottom: [i32; 2],
    pub hole: i32,
    pub shapes: [u8; 3],
    pub rotation: f64,
    pub plated: bool,
    pub stack: u8,
    pub paste: i32,
    pub mask: i32,
    pub paste_mode: u8,
    pub mask_mode: u8,
    pub sr6: Option<Sr6>,
}

/// The size-and-shape block's fields read (top layer only).
#[derive(Clone, Debug, PartialEq)]
pub struct Sr6 {
    pub hole_shape: u8,
    pub slot: i32,
    pub hole_rotation: f64,
    pub offset: [i32; 2],
    pub rounded: bool,
    pub shape: u8,
    pub radius_pct: u8,
    /// A full stack's mid layers 1–29 (ryueda 22.B): each one's size
    /// (x from byte 0, y from 116) and shape (from 232). Confirmed on
    /// titan's two full-stack pads, whose entries all repeat the pad's
    /// own mid size.
    pub mids: Vec<([i32; 2], u8)>,
}

/// One footprint, as read.
#[derive(Clone, Debug, PartialEq)]
pub struct Raw {
    pub name: String,
    pub params: Props,
    /// `WideStrings`' texts, by index.
    pub wide: Vec<String>,
    pub prims: Vec<Prim>,
}

/// An embedded model's record (`Library/Models/Data`).
#[derive(Clone, Debug, PartialEq)]
pub struct ModelRec {
    pub index: usize,
    pub name: String,
}

/// A footprint library, read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PcbLib {
    pub footprints: Vec<Raw>,
    /// Embedded models by their `ID`, uppercased.
    pub models: BTreeMap<String, ModelRec>,
    /// The models' compressed streams, by index.
    pub model_streams: BTreeMap<usize, Vec<u8>>,
    pub text: Text,
}

fn i32_at(b: &[u8], off: usize) -> Option<i32> {
    b.get(off..off + 4)
        .map(|s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn f64_at(b: &[u8], off: usize) -> Option<f64> {
    let s = b.get(off..off + 8)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(s);
    Some(f64::from_le_bytes(a)).filter(|v| v.is_finite())
}

/// Field accessors over a block that fail with `Bad` naming the field.
struct Block<'a> {
    stream: &'a str,
    b: &'a [u8],
    at: usize,
}

impl Block<'_> {
    fn bad(&self, field: &str) -> Bad {
        Bad::new(
            self.stream,
            self.at,
            "record",
            format!("a block of {} bytes has no {field}", self.b.len()),
        )
    }
    fn i32(&self, off: usize, field: &str) -> Result<i32, Bad> {
        i32_at(self.b, off).ok_or_else(|| self.bad(field))
    }
    fn f64(&self, off: usize, field: &str) -> Result<f64, Bad> {
        f64_at(self.b, off).ok_or_else(|| self.bad(field))
    }
    fn u8(&self, off: usize, field: &str) -> Result<u8, Bad> {
        self.b.get(off).copied().ok_or_else(|| self.bad(field))
    }
    fn layer(&self) -> Result<u8, Bad> {
        self.u8(0, "layer")
    }
    fn pt(&self, off: usize, field: &str) -> Result<[i32; 2], Bad> {
        Ok([self.i32(off, field)?, self.i32(off + 4, field)?])
    }
}

/// Vertices: a u32 count and that many pairs of f64.
fn vertices(c: &mut Cursor<'_>) -> Result<Vec<[f64; 2]>, Bad> {
    let n = c.u32()? as usize;
    if n > c.bytes.len() / 16 + 1 {
        return Err(c.bad(format!("{n} vertices in a block too short for them")));
    }
    (0..n).map(|_| Ok([c.f64()?, c.f64()?])).collect()
}

/// A primitive's common prefix, the first 13 bytes of its main block
/// (AltiumSharp `PcbLibReader.cs` 1021–1033): its layer, flags, and its
/// net, polygon and component by index (`0xFFFF` none; in a library
/// always none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prefix {
    pub layer: u8,
    pub flags: u16,
    pub net: Option<u16>,
    pub polygon: Option<u16>,
    pub component: Option<u16>,
}

fn u16_at(b: &[u8], off: usize) -> Option<u16> {
    b.get(off..off + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
}

/// A block's prefix.
pub fn prefix_of(b: &[u8]) -> Prefix {
    let idx = |off| u16_at(b, off).filter(|v| *v != 0xFFFF);
    Prefix {
        layer: b.first().copied().unwrap_or(0),
        flags: u16_at(b, 1).unwrap_or(0),
        net: idx(3),
        polygon: idx(5),
        component: idx(7),
    }
}

/// The primitive whose object id `id` was just read from `c`.
pub fn prim(
    id: u8,
    id_at: usize,
    c: &mut Cursor<'_>,
    text: &mut Text,
) -> Result<(Prefix, Prim), Bad> {
    let stream = c.stream;
    if id == 2 {
        let (pad, prefix) = pad6(c)?;
        return Ok((prefix, Prim::Pad(Box::new(pad))));
    }
    let (b, at) = c.block()?;
    let blk = Block { stream, b, at };
    let prefix = prefix_of(b);
    let p = match id {
        1 => Prim::Arc {
            layer: blk.layer()?,
            c: blk.pt(13, "centre")?,
            radius: blk.i32(21, "radius")?,
            start: blk.f64(25, "start angle")?,
            end: blk.f64(33, "end angle")?,
            width: blk.i32(41, "width")?,
        },
        3 => Prim::Via {
            c: blk.pt(13, "place")?,
            diameter: blk.i32(21, "diameter")?,
            hole: blk.i32(25, "hole")?,
            span: [
                b.get(29).copied().unwrap_or(1),
                b.get(30).copied().unwrap_or(32),
            ],
            stack: ViaStack::of(b),
        },
        4 => Prim::Track {
            layer: blk.layer()?,
            a: blk.pt(13, "start")?,
            b: blk.pt(21, "end")?,
            width: blk.i32(29, "width")?,
        },
        5 => {
            let s = c.string_block()?;
            Prim::Text {
                layer: blk.layer()?,
                at: blk.pt(13, "place")?,
                height: blk.i32(21, "height")?,
                rotation: blk.f64(27, "rotation")?,
                stroke: blk.i32(36, "stroke width")?,
                wide: i32_at(b, 115).unwrap_or(-1),
                text: s,
                mirrored: b.get(35).is_some_and(|v| *v != 0),
                comment: b.get(40).is_some_and(|v| *v != 0),
                designator: b.get(41).is_some_and(|v| *v != 0),
                flipped: false,
                font: b.get(43).copied().unwrap_or(0),
            }
        }
        6 => Prim::Fill {
            layer: blk.layer()?,
            a: blk.pt(13, "corner")?,
            b: blk.pt(21, "corner")?,
            rotation: blk.f64(29, "rotation")?,
        },
        11 | 12 => {
            let holes = u16::from_le_bytes([blk.u8(14, "holes")?, blk.u8(15, "holes")?]);
            let mut inner = Cursor::new(stream, b, at);
            inner.at = 18;
            let params = inner.params(text)?;
            let outline = vertices(&mut inner)?;
            if id == 11 {
                Prim::Region {
                    layer: blk.layer()?,
                    params,
                    outline,
                    holes: usize::from(holes),
                }
            } else {
                Prim::Body {
                    layer: blk.layer()?,
                    params,
                }
            }
        }
        other => {
            return Err(Bad::new(
                stream,
                id_at,
                "record",
                format!("object {other} isn't a library primitive"),
            ));
        }
    };
    Ok((prefix, p))
}

/// A footprint's `Data`: its name, then its primitives.
pub fn prims(stream: &str, data: &[u8], text: &mut Text) -> Result<(String, Vec<Prim>), Bad> {
    let mut c = Cursor::new(stream, data, 0);
    let name = c.string_block()?;
    let mut out = Vec::new();
    while !c.done() {
        let id_at = c.at;
        let id = c.u8()?;
        out.push(prim(id, id_at, &mut c, text)?.1);
    }
    Ok((name, out))
}

/// A pad's six blocks from `c`, and its main block's prefix.
fn pad6(c: &mut Cursor<'_>) -> Result<(Pad6, Prefix), Bad> {
    let name = c.string_block()?;
    c.string_block()?;
    c.string_block()?;
    c.block()?;
    let (b, at) = c.block()?;
    let blk = Block {
        stream: c.stream,
        b,
        at,
    };
    let (sr6, sr6_at) = c.block()?;
    let sr = Block {
        stream: c.stream,
        b: sr6,
        at: sr6_at,
    };
    let sr6 = if sr6.len() >= 596 {
        Some(Sr6 {
            hole_shape: sr.u8(262, "hole shape")?,
            slot: sr.i32(263, "slot length")?,
            hole_rotation: sr.f64(267, "hole rotation")?,
            offset: [sr.i32(275, "offset")?, sr.i32(403, "offset")?],
            rounded: sr.u8(531, "rounded")? != 0,
            shape: sr.u8(532, "shape")?,
            radius_pct: sr.u8(564, "corner radius")?,
            mids: (0..29)
                .map(|k| {
                    Ok((
                        [sr.i32(4 * k, "mid size")?, sr.i32(116 + 4 * k, "mid size")?],
                        sr.u8(232 + k, "mid shape")?,
                    ))
                })
                .collect::<Result<_, Bad>>()?,
        })
    } else {
        None
    };
    let prefix = prefix_of(b);
    Ok((
        Pad6 {
            name,
            layer: blk.layer()?,
            at: blk.pt(13, "place")?,
            top: blk.pt(21, "top size")?,
            mid: blk.pt(29, "mid size")?,
            bottom: blk.pt(37, "bottom size")?,
            hole: blk.i32(45, "hole")?,
            shapes: [
                blk.u8(49, "shape")?,
                blk.u8(50, "shape")?,
                blk.u8(51, "shape")?,
            ],
            rotation: blk.f64(52, "rotation")?,
            plated: blk.u8(60, "plated")? != 0,
            stack: blk.u8(62, "stack mode")?,
            paste: i32_at(b, 86).unwrap_or(0),
            mask: i32_at(b, 90).unwrap_or(0),
            paste_mode: b.get(101).copied().unwrap_or(0),
            mask_mode: b.get(102).copied().unwrap_or(0),
            sr6,
        },
        prefix,
    ))
}

/// A footprint's storage when `SectionKeys` doesn't name it.
fn storage_of(name: &str, keys: &BTreeMap<String, String>) -> String {
    keys.get(name)
        .cloned()
        .unwrap_or_else(|| super::schlib::storage_name(name))
}

/// `UNICODE__X`'s decimal UTF-16 units as text.
fn units16(stream: &str, v: &str) -> Result<String, Bad> {
    let us: Result<Vec<u16>, _> = v.split(',').map(|s| s.trim().parse::<u16>()).collect();
    us.ok()
        .and_then(|u| String::from_utf16(&u).ok())
        .ok_or_else(|| Bad::new(stream, 0, "text", "UTF-16 code units that don't decode"))
}

/// A `.PcbLib` from its bytes.
pub fn read(bytes: &[u8]) -> Result<PcbLib, Bad> {
    let c = ryu_cfb::Cfb::parse(bytes).map_err(|e| super::cfb_bad(&e, ""))?;
    let mut text = Text::default();
    let head = stream(&c, "FileHeader")?;
    // `PCB 6.0 Binary Library File`: here the u32 before the Pascal
    // string is the string's length, not the block's (observed), so the
    // text is judged as it lies.
    let title = String::from_utf8_lossy(&head[..head.len().min(40)]);
    if !title.contains("PCB") || !title.contains("Binary Library") {
        return Err(Bad::new(
            "FileHeader",
            0,
            "not_compound",
            "not a footprint library: its header",
        ));
    }
    let mut keys = BTreeMap::new();
    if c.find("SectionKeys").is_some() {
        let s = stream(&c, "SectionKeys")?;
        let mut k = Cursor::new("SectionKeys", &s, 0);
        let n = k.u32()?;
        for _ in 0..n.min(1_000_000) {
            let (b, at) = k.block()?;
            let mut lc = Cursor::new("SectionKeys", b, at);
            let lib = lc.pstr()?;
            let st = k.string_block()?;
            keys.insert(lib, st);
        }
    }
    let data = stream(&c, "Library/Data")?;
    let mut d = Cursor::new("Library/Data", &data, 0);
    d.params(&mut text)?;
    let n = d.u32()? as usize;
    if n > data.len() {
        return Err(d.bad(format!("{n} footprints listed in {} bytes", data.len())));
    }
    let names: Vec<String> = (0..n).map(|_| d.string_block()).collect::<Result<_, _>>()?;
    let mut footprints = Vec::with_capacity(n);
    for name in names {
        let st = storage_of(&name, &keys);
        let dname = format!("{st}/Data");
        let (_, prims) = prims(&dname, &stream(&c, &dname)?, &mut text)?;
        let pname = format!("{st}/Parameters");
        let mut params = if c.find(&pname).is_some() {
            let p = stream(&c, &pname)?;
            Cursor::new(&pname, &p, 0).params(&mut text)?
        } else {
            Props::default()
        };
        // Non-ASCII values as UTF-16 units (AltiumSharp `PcbDocReader.cs`
        // 464–483).
        let wides: Vec<(String, String)> = params
            .0
            .iter()
            .filter_map(|(k, v)| Some((k.strip_prefix("UNICODE__")?.to_owned(), v.clone())))
            .collect();
        for (k, v) in wides {
            params.0.insert(k, units16(&pname, &v)?);
        }
        let wname = format!("{st}/WideStrings");
        let mut wide = Vec::new();
        if c.find(&wname).is_some() {
            let w = stream(&c, &wname)?;
            let p = Cursor::new(&wname, &w, 0).params(&mut text)?;
            for i in 0..10_000 {
                match p.get(&format!("ENCODEDTEXT{i}")) {
                    Some(v) => wide.push(units16(&wname, v)?),
                    None => break,
                }
            }
        }
        footprints.push(Raw {
            name,
            params,
            wide,
            prims,
        });
    }
    let mut models = BTreeMap::new();
    let mut model_streams = BTreeMap::new();
    if c.find("Library/Models/Data").is_some() {
        let m = stream(&c, "Library/Models/Data")?;
        let mut mc = Cursor::new("Library/Models/Data", &m, 0);
        let mut index = 0;
        while !mc.done() {
            let p = mc.params(&mut text)?;
            if let Some(id) = p.get("ID") {
                let path = format!("Library/Models/{index}");
                if c.find(&path).is_some() {
                    model_streams.insert(index, stream(&c, &path)?);
                }
                models.insert(
                    id.to_ascii_uppercase(),
                    ModelRec {
                        index,
                        name: p.get("NAME").unwrap_or("model").to_owned(),
                    },
                );
            }
            index += 1;
        }
    }
    Ok(PcbLib {
        footprints,
        models,
        model_streams,
        text,
    })
}

impl PcbLib {
    /// Model `id`'s STEP text, inflated (at most [`MODEL_LIMIT`] bytes).
    pub fn model_bytes(&self, id: &str) -> Option<Result<Vec<u8>, Bad>> {
        let m = self.models.get(&id.to_ascii_uppercase())?;
        let z = self.model_streams.get(&m.index)?;
        Some(inflate(
            &format!("Library/Models/{}", m.index),
            z,
            MODEL_LIMIT,
        ))
    }
}

/// How mechanical layers are named (question 1675): `15` → `courtyard`.
pub type Mechanical = BTreeMap<u8, String>;

/// Where a primitive on Altium layer `n` goes: a ryueda layer, the
/// keep-out (`None` with `true`), or nowhere (`None`).
pub(crate) fn layer_of(n: u8, top: bool, mech: &Mechanical) -> (Option<String>, bool) {
    let side = |t: &str, b: &str| Some(if top { t } else { b }.to_owned());
    let l = match n {
        1 => Some("copper.top".to_owned()),
        32 => Some("copper.bottom".to_owned()),
        2..=31 => Some("copper.inner".to_owned()),
        74 => Some("copper.all".to_owned()),
        33 => Some("silk.top".to_owned()),
        34 => Some("silk.bottom".to_owned()),
        35 => Some("paste.top".to_owned()),
        36 => Some("paste.bottom".to_owned()),
        37 => Some("mask.top".to_owned()),
        38 => Some("mask.bottom".to_owned()),
        56 => return (None, true),
        57..=72 => {
            let m = n - 56;
            match mech.get(&m).map(String::as_str) {
                Some("courtyard") => side("courtyard.top", "courtyard.bottom"),
                Some("fab") => side("fab.top", "fab.bottom"),
                Some("edge") => Some("edge".to_owned()),
                _ => Some(format!("user.{m}")),
            }
        }
        _ => None,
    };
    (l, false)
}

/// A body's placement of its model, from its parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyRef {
    pub model_id: String,
    pub embedded: bool,
    pub offset_nm: [i64; 3],
    pub rotation_mdeg: [i64; 3],
    pub overall_height_nm: Option<i64>,
}

/// A length written with its unit (`125.9843mil`, `3.2mm`), or bare
/// internal units.
pub fn length_text(v: &str, r: &mut Rounding) -> Option<i64> {
    let v = v.trim();
    if let Some(n) = v.strip_suffix("mil") {
        let (nm, rounded) = crate::coord::exact(n.trim(), 25_400)?;
        if rounded {
            r.count += 1;
        }
        Some(units::snap(nm, r))
    } else if let Some(n) = v.strip_suffix("mm") {
        let (nm, rounded) = crate::coord::exact(n.trim(), 1_000_000)?;
        if rounded {
            r.count += 1;
        }
        Some(nm)
    } else {
        let f: f64 = v.parse().ok()?;
        units::nm_f64(f, r)
    }
}

/// What a footprint's mapping noted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Noted {
    pub ignored: BTreeSet<String>,
    /// Altium layers with no place, and how many primitives were there.
    pub unmapped: BTreeMap<u8, usize>,
    /// Regions' holes left out.
    pub holes: usize,
}

impl Noted {
    /// What the mapping of `source`'s footprints noted, as warnings.
    pub fn faults(&self, source: &str) -> Vec<crate::fault::Fault> {
        use crate::fault::Fault;
        let mut out = Vec::new();
        if self.holes > 0 {
            out.push(
                Fault::warning(
                    Code::ImportDropped,
                    format!(
                        "{source}: {} holes in footprint regions left out",
                        self.holes
                    ),
                )
                .with("source", source)
                .with("item", "footprints")
                .with("reason", "region_hole"),
            );
        }
        if !self.ignored.is_empty() {
            let list: Vec<&str> = self.ignored.iter().map(String::as_str).collect();
            out.push(
                Fault::warning(
                    Code::ImportIgnored,
                    format!("{source}: ryueda has no place for {}", list.join(", ")),
                )
                .with("source", source)
                .with("item", "footprints")
                .with("fields", &list),
            );
        }
        if !self.unmapped.is_empty() {
            let list: Vec<String> = self.unmapped.keys().map(u8::to_string).collect();
            out.push(
                Fault::warning(
                    Code::ImportLayerUnmapped,
                    format!(
                        "{source}: Altium layers {} have no ryueda equivalent; what is on them is left out",
                        list.join(", ")
                    ),
                )
                .with("source", source)
                .with("item", "footprints")
                .with("layers", &list),
            );
        }
        out
    }
}

/// A refusal of one footprint: `import_unsupported` with its reason.
fn unsupported(name: &str, reason: &str, what: String) -> Error {
    Error::new(Code::ImportUnsupported, format!("{name}: {what}"))
        .with("item", name)
        .with("reason", reason)
}

/// A footprint's numberless plated holes (Altium's vias in a footprint)
/// that lie in one numbered pad's copper take its number, so its net, as
/// Altium joins them (ryueda 11.F: gbpp's U2 had three thermal vias in its
/// exposed pad, netless and shorted to GND). A hole in no numbered pad, or
/// in pads of two numbers, keeps none.
fn in_numbered_pads(f: &mut Footprint) {
    let numbered: Vec<(String, [i64; 2], [i64; 2], i64)> = f
        .pads
        .values()
        .filter_map(|p| Some((p.number.clone()?, p.at, p.size, p.rotation_mdeg)))
        .collect();
    for p in f.pads.values_mut() {
        if p.number.is_some() || p.kind != PadKind::Through {
            continue;
        }
        let mut found: Option<&String> = None;
        let mut two = false;
        for (n, at, size, rot) in &numbered {
            let local = turn([p.at[0] - at[0], p.at[1] - at[1]], -rot);
            if 2 * local[0].abs() <= size[0] && 2 * local[1].abs() <= size[1] {
                match found {
                    Some(m) if m != n => two = true,
                    _ => found = Some(n),
                }
            }
        }
        if !two && let Some(n) = found {
            p.number = Some(n.clone());
        }
    }
}

/// The smallest ring a footprint's plated round holes leave: the pad's
/// lesser side less the drill, halved. Altium states no pad-ring rule, so
/// an import's preset is no stricter than the source's own pads (ryueda
/// 11.F: gbpp's U2 thermal vias, 0.1016 mm, against the preset's 0.15).
pub fn least_ring(f: &Footprint) -> Option<i64> {
    f.pads
        .values()
        .filter(|p| p.kind == PadKind::Through)
        .filter_map(|p| match p.drill {
            Some(Drill::Round { diameter_nm, .. }) => {
                Some((p.size[0].min(p.size[1]) - diameter_nm) / 2)
            }
            _ => None,
        })
        .filter(|r| *r > 0)
        .min()
}

/// `p` turned by `mdeg` about the origin, rounded half to even.
fn turn(p: [i64; 2], mdeg: i64) -> [i64; 2] {
    if mdeg.rem_euclid(360_000) == 0 {
        return p;
    }
    let t = (mdeg as f64) / 1000.0 * std::f64::consts::PI / 180.0;
    let (s, c) = (ryu_math::sin(t), ryu_math::cos(t));
    let (x, y) = (p[0] as f64, p[1] as f64);
    [
        (x * c - y * s).round_ties_even() as i64,
        (x * s + y * c).round_ties_even() as i64,
    ]
}

impl Pad6 {
    /// The pad (AltiumSharp `Models/Pcb/PcbPad.cs` 8–24 for shapes and
    /// hole shapes).
    pub fn pad(&self, fp: &str, r: &mut Rounding, noted: &mut Noted) -> Result<Pad, Error> {
        let nm = |v: i32, r: &mut Rounding| units::nm(i64::from(v), r);
        let both_masks = || {
            vec![
                "copper.all".to_owned(),
                "mask.top".into(),
                "mask.bottom".into(),
            ]
        };
        let (kind, layers) = match (self.layer, self.plated) {
            (1, _) => (
                PadKind::Smd,
                vec![
                    "copper.top".to_owned(),
                    "mask.top".into(),
                    "paste.top".into(),
                ],
            ),
            (32, _) => (
                PadKind::Smd,
                vec![
                    "copper.bottom".to_owned(),
                    "mask.bottom".into(),
                    "paste.bottom".into(),
                ],
            ),
            (74, true) => (PadKind::Through, both_masks()),
            (74, false) => (PadKind::Npth, both_masks()),
            (l, _) => {
                return Err(unsupported(
                    fp,
                    "pad_layer",
                    format!(
                        "pad {} is on layer {l}, not top, bottom or multi-layer",
                        self.name
                    ),
                ));
            }
        };
        let size = [nm(self.top[0], r), nm(self.top[1], r)];
        let (code, pct) = match &self.sr6 {
            Some(s) if s.rounded => (s.shape, s.radius_pct),
            _ => (self.shapes[0], 0),
        };
        let shape_code = |code: u8, size: [i64; 2], pct: u8| -> Option<PadShape> {
            Some(match code {
                1 if size[0] == size[1] => PadShape::Circle,
                1 => PadShape::Oval,
                2 => PadShape::Rect,
                // An octagon: each corner cut by (1 − 1/√2) of the
                // smaller side, 29.2893 %.
                3 => PadShape::Chamfered {
                    ratio_ppm: 292_893,
                    corners: vec![
                        Corner::TopLeft,
                        Corner::TopRight,
                        Corner::BottomLeft,
                        Corner::BottomRight,
                    ],
                    round_ratio_ppm: 0,
                },
                // The corner radius in percent of the smaller side: 50 %
                // is a full round (Celeron's override of a round pad,
                // observed).
                9 => PadShape::Roundrect {
                    ratio_ppm: (i64::from(pct) * 10_000).min(500_000),
                },
                _ => return None,
            })
        };
        let Some(shape) = shape_code(code, size, pct) else {
            return Err(unsupported(
                fp,
                "pad_shape",
                format!("pad {} has shape {code}", self.name),
            ));
        };
        // Its mid and bottom (ryueda 22.B, #1402): a through pad's stack
        // where they differ from its top; an SMD pad has one layer. A 0
        // size says none was given (us-plus-cpm's mode 1 pads): the top's. A
        // full stack (mode 2) names each mid layer in the size-and-shape
        // block: one size on every mid is its inner pad; sizes that
        // differ by layer are noted, its mid size kept.
        let stack = match (self.stack, kind) {
            (0, _) => None,
            (mode, PadKind::Through) => {
                let mut mid = (self.mid, self.shapes[1]);
                if mode == 2
                    && let Some(sr) = &self.sr6
                {
                    let given: BTreeSet<([i32; 2], u8)> = sr
                        .mids
                        .iter()
                        .filter(|(sz, _)| sz[0] > 0 && sz[1] > 0)
                        .copied()
                        .collect();
                    match given.len() {
                        0 => {}
                        1 => mid = *given.first().expect("one"),
                        _ => {
                            noted.ignored.insert("pad.stack.full".into());
                        }
                    }
                }
                let mut side = |sz: [i32; 2], code: u8| {
                    if sz[0] <= 0 || sz[1] <= 0 {
                        return None;
                    }
                    let at = [nm(sz[0], r), nm(sz[1], r)];
                    let s = shape_code(code, at, pct).unwrap_or_else(|| shape.clone());
                    (at != size || s != shape).then_some(LayerPad { shape: s, size: at })
                };
                let st = PadStack {
                    inner: side(mid.0, mid.1),
                    bottom: side(self.bottom, self.shapes[2]),
                    layers: BTreeMap::new(),
                };
                (st.inner.is_some() || st.bottom.is_some()).then_some(st)
            }
            _ => {
                if self.mid != self.top || self.bottom != self.top {
                    noted.ignored.insert("pad.stack".into());
                }
                None
            }
        };
        let rotation_mdeg = units::mdeg(self.rotation, r);
        let off = self
            .sr6
            .as_ref()
            .map_or([0, 0], |s| [nm(s.offset[0], r), nm(s.offset[1], r)]);
        let at = [nm(self.at[0], r) + off[0], nm(self.at[1], r) + off[1]];
        let drill_offset = turn([-off[0], -off[1]], -rotation_mdeg);
        let drill = match kind {
            PadKind::Through | PadKind::Npth if self.hole > 0 => {
                let d = nm(self.hole, r);
                match self.sr6.as_ref().map_or(0, |s| s.hole_shape) {
                    0 => Some(Drill::Round {
                        diameter_nm: d,
                        offset: drill_offset,
                    }),
                    2 => {
                        let s = self.sr6.as_ref().expect("a slot has its block");
                        let len = nm(s.slot, r);
                        let rel =
                            (units::mdeg(s.hole_rotation, r) - rotation_mdeg).rem_euclid(180_000);
                        let size = match rel {
                            0 => [len, d],
                            90_000 => [d, len],
                            _ => {
                                return Err(unsupported(
                                    fp,
                                    "slot_rotation",
                                    format!(
                                        "pad {}'s slot is turned {rel} mdeg from the pad",
                                        self.name
                                    ),
                                ));
                            }
                        };
                        Some(Drill::Slot {
                            size,
                            offset: drill_offset,
                        })
                    }
                    _ => {
                        return Err(unsupported(
                            fp,
                            "square_hole",
                            format!("pad {} has a square hole", self.name),
                        ));
                    }
                }
            }
            PadKind::Through | PadKind::Npth => {
                return Err(unsupported(
                    fp,
                    "pad_hole",
                    format!("through pad {} has no hole", self.name),
                ));
            }
            _ => {
                if self.hole > 0 {
                    noted.ignored.insert("pad.hole".into());
                }
                None
            }
        };
        let mut margins = Margins::default();
        if self.mask_mode == 2 {
            margins.mask_margin_nm = Some(nm(self.mask, r));
        }
        if self.paste_mode == 2 {
            margins.paste_margin_nm = Some(nm(self.paste, r));
        }
        Ok(Pad {
            stack,
            unused: Default::default(),
            paste: None,
            number: (!self.name.is_empty()).then(|| self.name.clone()),
            kind,
            shape,
            at,
            rotation_mdeg,
            size,
            drill,
            layers,
            margins,
            thermal: None,
            property: None,
            die_length_nm: None,
        })
    }
}

/// A text primitive as the footprint holds it: its string, its layer and
/// its place as a field (in the footprint's frame), its box measured on
/// the string drawn. A field's string is the placed designator or
/// comment, which a library footprint doesn't know: there its box is the
/// length a KiCad field has before it's placed (`REF**`, `VALUE`; plan
/// 23.B, Task 6); a board's part gives its own (`placed`, #1815). `Err`
/// is a layer ryueda doesn't map.
fn text_field(
    p: &Prim,
    raw: &Raw,
    mech: &Mechanical,
    r: &mut Rounding,
    placed: Option<(&str, &str)>,
) -> Result<(String, String, Field), u8> {
    let Prim::Text {
        layer,
        at,
        height,
        rotation,
        stroke,
        wide,
        text,
        mirrored,
        flipped,
        ..
    } = p
    else {
        unreachable!("a text primitive")
    };
    let nm = |v: i32, r: &mut Rounding| units::nm(i64::from(v), r);
    let text = usize::try_from(*wide)
        .ok()
        .and_then(|i| raw.wide.get(i).cloned())
        .unwrap_or_else(|| text.clone());
    let Some(l) = layer_of(*layer, true, mech).0 else {
        return Err(*layer);
    };
    let h = nm(*height, r);
    let stroke = nm(*stroke, r);
    // Altium's height is the box's outer height; ryueda's size the
    // stroke's centreline (#1685).
    let s = (h - stroke).max(stroke);
    let rot = units::mdeg(*rotation, r);
    let drawn = match (text.to_ascii_lowercase().as_str(), placed) {
        (".designator", Some((d, _))) if !d.is_empty() => d,
        (".comment", Some((_, c))) if !c.is_empty() => c,
        (".designator", _) => "REF**",
        (".comment", _) => "VALUE",
        _ => text.as_str(),
    };
    let corner = [nm(at[0], r), nm(at[1], r)];
    // A bottom part's text, in its mirror-image frame, hangs from its
    // upper corner.
    let up = if *flipped { -h } else { h };
    let centre = crate::board::text::from_corner(drawn, corner, rot, [s, up], *mirrored);
    let field = Field {
        layer: l.clone(),
        at: centre,
        rotation_mdeg: rot,
        size_nm: [s, s],
        thickness_nm: stroke,
        hidden: false,
        // Its own mirror in the footprint's front form (#1814): a bottom
        // part's mirrored text (Altium's way for back silk) is the front's
        // plain text.
        mirrored: (*mirrored != *flipped).then_some(true),
    };
    Ok((text, l, field))
}

/// A board part's designator and comment fields measured on its own
/// strings (#1815): `to_footprint`'s fields, but each box the length of
/// the string the board places, so its corner is where Altium put it.
pub fn placed_fields(
    raw: &Raw,
    mech: &Mechanical,
    designator: &str,
    comment: &str,
) -> crate::footprint::Fields {
    let mut out = crate::footprint::Fields::default();
    // Rounding already noted by `to_footprint` over the same primitives.
    let r = &mut Rounding::default();
    for p in &raw.prims {
        if !matches!(p, Prim::Text { .. }) {
            continue;
        }
        if let Ok((text, _, field)) = text_field(p, raw, mech, r, Some((designator, comment))) {
            match text.to_ascii_lowercase().as_str() {
                ".designator" => out.reference = Some(field),
                ".comment" => out.value = Some(field),
                _ => {}
            }
        }
    }
    out
}

/// A footprint and its bodies' model placements.
pub fn to_footprint(
    raw: &Raw,
    mech: &Mechanical,
    r: &mut Rounding,
    noted: &mut Noted,
) -> Result<(Footprint, Vec<BodyRef>), Error> {
    let nm = |v: i32, r: &mut Rounding| units::nm(i64::from(v), r);
    let pt = |p: [i32; 2], r: &mut Rounding| [nm(p[0], r), nm(p[1], r)];
    let mut f = Footprint {
        name: raw.name.clone(),
        description: raw.params.get("DESCRIPTION").unwrap_or("").to_owned(),
        tags: Vec::new(),
        mount: Mount::Smd,
        flags: Vec::new(),
        margins: Margins::default(),
        pads: BTreeMap::new(),
        graphics: BTreeMap::new(),
        keepouts: BTreeMap::new(),
        fields: Default::default(),
        models: Vec::new(),
        height_nm: raw
            .params
            .get("HEIGHT")
            .and_then(|h| length_text(h, r))
            .filter(|&h| h > 0),
        standoff_nm: None,
        jumpers: Vec::new(),
        net_ties: Vec::new(),
        assembly: Default::default(),
    };
    let id = |k: &str, n: usize| Id::parse(&format!("{k}{n}"), "footprint object").expect("an ID");
    let mut bodies = Vec::new();
    let graphic = |f: &mut Footprint, layer: String, shape: Shape| {
        let n = f.graphics.len() + 1;
        f.graphics.insert(id("g", n), Graphic { layer, shape });
    };
    let keepout = |f: &mut Footprint, polygon: Vec<[i64; 2]>| {
        let n = f.keepouts.len() + 1;
        f.keepouts.insert(
            id("k", n),
            Keepout {
                polygon,
                keeps: vec![Keep::Copper],
                layers: vec!["copper.all".into()],
                max_height_nm: None,
            },
        );
    };
    for p in &raw.prims {
        match p {
            Prim::Pad(pd) => {
                let pad = pd.pad(&raw.name, r, noted)?;
                if pad.kind == PadKind::Through {
                    f.mount = Mount::Through;
                }
                let n = f.pads.len() + 1;
                f.pads.insert(id("p", n), pad);
            }
            Prim::Via {
                c,
                diameter,
                hole,
                stack,
                ..
            } => {
                let d = nm(*diameter, r);
                let n = f.pads.len() + 1;
                // A library knows no board's layers: Altium's ids name
                // them (1 top, 2–31 its mid layers, 32 bottom).
                let by_id = |id: u8| match id {
                    1 => Some(crate::board::file::CopperLayer::Top),
                    32 => Some(crate::board::file::CopperLayer::Bottom),
                    2..=31 => Some(crate::board::file::CopperLayer::Inner(id - 1)),
                    _ => None,
                };
                let (by, unused) = super::board::via_stack(stack, d, &by_id, r);
                let stack = (!by.is_empty()).then(|| crate::footprint::PadStack {
                    layers: by
                        .into_iter()
                        .map(|(l, d)| {
                            (
                                l,
                                crate::footprint::LayerPad {
                                    shape: PadShape::Circle,
                                    size: [d, d],
                                },
                            )
                        })
                        .collect(),
                    ..Default::default()
                });
                f.pads.insert(
                    id("p", n),
                    Pad {
                        stack,
                        unused,
                        paste: None,
                        number: None,
                        kind: PadKind::Through,
                        shape: PadShape::Circle,
                        at: pt(*c, r),
                        rotation_mdeg: 0,
                        size: [d, d],
                        drill: Some(Drill::Round {
                            diameter_nm: nm(*hole, r),
                            offset: [0, 0],
                        }),
                        layers: vec!["copper.all".into()],
                        margins: Margins::default(),
                        thermal: None,
                        property: None,
                        die_length_nm: None,
                    },
                );
            }
            Prim::Track { layer, a, b, width } => {
                let (a, b, w) = (pt(*a, r), pt(*b, r), nm(*width, r));
                match layer_of(*layer, true, mech) {
                    (Some(l), _) => graphic(
                        &mut f,
                        l,
                        Shape::Line {
                            start: a,
                            end: b,
                            width_nm: w,
                        },
                    ),
                    (None, true) => keepout(&mut f, band(a, b, w)),
                    (None, false) => *noted.unmapped.entry(*layer).or_default() += 1,
                }
            }
            Prim::Arc {
                layer,
                c,
                radius,
                start,
                end,
                width,
            } => {
                let (c, rad, w) = (pt(*c, r), nm(*radius, r), nm(*width, r));
                let Some(l) = layer_of(*layer, true, mech).0 else {
                    *noted.unmapped.entry(*layer).or_default() += 1;
                    continue;
                };
                let s = units::mdeg(*start, r);
                let mut e = units::mdeg(*end, r);
                let shape = if s == e {
                    Shape::Circle {
                        center: c,
                        radius_nm: rad,
                        width_nm: w,
                        fill: false,
                    }
                } else {
                    if e < s {
                        e += 360_000;
                    }
                    let on = |m: i64| {
                        let q = turn([rad, 0], m);
                        [c[0] + q[0], c[1] + q[1]]
                    };
                    Shape::Arc {
                        start: on(s),
                        mid: on((s + e) / 2),
                        end: on(e),
                        width_nm: w,
                    }
                };
                graphic(&mut f, l, shape);
            }
            Prim::Fill {
                layer,
                a,
                b,
                rotation,
            } => {
                let (a, b) = (pt(*a, r), pt(*b, r));
                let rot = units::mdeg(*rotation, r);
                let centre = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
                let corners: Vec<[i64; 2]> =
                    [[a[0], a[1]], [b[0], a[1]], [b[0], b[1]], [a[0], b[1]]]
                        .iter()
                        .map(|q| {
                            let t = turn([q[0] - centre[0], q[1] - centre[1]], rot);
                            [centre[0] + t[0], centre[1] + t[1]]
                        })
                        .collect();
                match layer_of(*layer, true, mech) {
                    (Some(l), _) if rot == 0 => graphic(
                        &mut f,
                        l,
                        Shape::Rect {
                            start: a,
                            end: b,
                            width_nm: 0,
                            fill: true,
                        },
                    ),
                    (Some(l), _) => graphic(
                        &mut f,
                        l,
                        Shape::Polygon {
                            points: corners,
                            width_nm: 0,
                            fill: true,
                        },
                    ),
                    (None, true) => keepout(&mut f, corners),
                    (None, false) => *noted.unmapped.entry(*layer).or_default() += 1,
                }
            }
            Prim::Region {
                layer,
                params,
                outline,
                holes,
            } => {
                let pts: Option<Vec<[i64; 2]>> = outline
                    .iter()
                    .map(|v| Some([units::nm_f64(v[0], r)?, units::nm_f64(v[1], r)?]))
                    .collect();
                let Some(pts) = pts.filter(|p| p.len() >= 3) else {
                    noted.ignored.insert("region.outline".into());
                    continue;
                };
                let on = layer_of(*layer, true, mech);
                let copper = on.0.as_deref().is_some_and(|l| l.starts_with("copper."));
                // A region's KIND: 0 copper (or the layer's shape), 1 a
                // polygon cutout, no pour there, as the board's own
                // cutouts read (#1451: limesdr-usb's parts carry hundreds,
                // which drawn as copper filled the parts' pads' gaps in
                // the Gerbers and DRC); any other kind on copper isn't
                // copper.
                match (params.int("KIND"), copper) {
                    (0, _) => {}
                    (1, true) => {
                        let n = f.keepouts.len() + 1;
                        f.keepouts.insert(
                            id("k", n),
                            Keepout {
                                polygon: pts,
                                keeps: vec![Keep::Pours],
                                layers: vec![on.0.expect("a copper layer")],
                                max_height_nm: None,
                            },
                        );
                        continue;
                    }
                    (_, true) => {
                        noted.ignored.insert("region.kind".into());
                        continue;
                    }
                    (_, false) => {}
                }
                noted.holes += holes;
                match on {
                    (Some(l), _) => graphic(
                        &mut f,
                        l,
                        Shape::Polygon {
                            points: pts,
                            width_nm: 0,
                            fill: true,
                        },
                    ),
                    (None, true) => keepout(&mut f, pts),
                    (None, false) => *noted.unmapped.entry(*layer).or_default() += 1,
                }
            }
            Prim::Text { .. } => {
                let (text, l, field) = match text_field(p, raw, mech, r, None) {
                    Ok(x) => x,
                    Err(layer) => {
                        *noted.unmapped.entry(layer).or_default() += 1;
                        continue;
                    }
                };
                match text.to_ascii_lowercase().as_str() {
                    ".designator" => f.fields.reference = Some(field),
                    ".comment" => f.fields.value = Some(field),
                    _ if text.is_empty() => {}
                    _ => graphic(
                        &mut f,
                        l,
                        Shape::Text {
                            text,
                            at: field.at,
                            rotation_mdeg: field.rotation_mdeg,
                            size_nm: field.size_nm,
                            thickness_nm: field.thickness_nm,
                            hidden: false,
                            mirrored: field.mirrored,
                            justify: None,
                            outline: None,
                        },
                    ),
                }
            }
            Prim::Body { params, .. } => {
                let len = |k: &str, r: &mut Rounding| {
                    params.get(k).and_then(|v| length_text(v, r)).unwrap_or(0)
                };
                let deg = |k: &str, r: &mut Rounding| units::mdeg(params.real(k), r);
                bodies.push(BodyRef {
                    model_id: params.get("MODELID").unwrap_or("").to_owned(),
                    embedded: params.yes("MODEL.EMBED"),
                    offset_nm: [
                        len("MODEL.2D.X", r),
                        len("MODEL.2D.Y", r),
                        len("MODEL.3D.DZ", r),
                    ],
                    rotation_mdeg: [
                        deg("MODEL.3D.ROTX", r),
                        deg("MODEL.3D.ROTY", r),
                        deg("MODEL.3D.ROTZ", r),
                    ],
                    overall_height_nm: params
                        .get("OVERALLHEIGHT")
                        .and_then(|v| length_text(v, r))
                        .filter(|&h| h > 0),
                });
            }
        }
    }
    if f.height_nm.is_none() {
        f.height_nm = bodies.iter().filter_map(|b| b.overall_height_nm).max();
    }
    in_numbered_pads(&mut f);
    Ok((f, bodies))
}

/// A track's outline: the rectangle `width` wide along `a`–`b`.
pub(crate) fn band(a: [i64; 2], b: [i64; 2], width: i64) -> Vec<[i64; 2]> {
    let (dx, dy) = ((b[0] - a[0]) as f64, (b[1] - a[1]) as f64);
    let len = (dx * dx + dy * dy).sqrt();
    let h = width as f64 / 2.0;
    let (nx, ny) = if len == 0.0 {
        (0.0, h)
    } else {
        (-dy / len * h, dx / len * h)
    };
    let o = |p: [i64; 2], s: f64| {
        [
            p[0] + (s * nx).round_ties_even() as i64,
            p[1] + (s * ny).round_ties_even() as i64,
        ]
    };
    vec![o(a, 1.0), o(b, 1.0), o(b, -1.0), o(a, -1.0)]
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A block: u32 length then the bytes.
    pub(crate) fn block(b: &[u8]) -> Vec<u8> {
        let mut out = (b.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(b);
        out
    }

    pub(crate) fn string_block(s: &str) -> Vec<u8> {
        let mut b = vec![s.len() as u8];
        b.extend_from_slice(s.as_bytes());
        block(&b)
    }

    pub(crate) fn params_block(s: &str) -> Vec<u8> {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        block(&b)
    }

    /// The 13-byte prefix on `layer`.
    fn prefix(layer: u8) -> Vec<u8> {
        let mut b = vec![layer, 0x0C, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        b.extend_from_slice(&[0; 4]);
        b
    }

    fn i32s(v: &[i32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    pub(crate) fn track(layer: u8, a: [i32; 2], b: [i32; 2], w: i32) -> Vec<u8> {
        let mut x = prefix(layer);
        x.extend(i32s(&[a[0], a[1], b[0], b[1], w]));
        x.resize(45, 0);
        let mut out = vec![4];
        out.extend(block(&x));
        out
    }

    pub(crate) fn arc(layer: u8, c: [i32; 2], radius: i32, s: f64, e: f64, w: i32) -> Vec<u8> {
        let mut x = prefix(layer);
        x.extend(i32s(&[c[0], c[1], radius]));
        x.extend(s.to_le_bytes());
        x.extend(e.to_le_bytes());
        x.extend(i32s(&[w]));
        x.resize(60, 0);
        let mut out = vec![1];
        out.extend(block(&x));
        out
    }

    pub(crate) fn via(c: [i32; 2], d: i32, hole: i32) -> Vec<u8> {
        let mut x = prefix(74);
        x.extend(i32s(&[c[0], c[1], d, hole]));
        x.extend([1, 32]);
        x.resize(299, 0);
        let mut out = vec![3];
        out.extend(block(&x));
        out
    }

    pub(crate) fn region(layer: u8, params: &str, pts: &[[f64; 2]]) -> Vec<u8> {
        let mut x = prefix(layer);
        x.push(0);
        x.extend(0u16.to_le_bytes());
        x.extend([0, 0]);
        x.extend(params_block(params));
        x.extend((pts.len() as u32).to_le_bytes());
        for p in pts {
            x.extend(p[0].to_le_bytes());
            x.extend(p[1].to_le_bytes());
        }
        let mut out = vec![11];
        out.extend(block(&x));
        out
    }

    pub(crate) fn body(layer: u8, params: &str) -> Vec<u8> {
        let mut x = prefix(layer);
        x.extend([0; 5]);
        x.extend(params_block(params));
        x.extend(0u32.to_le_bytes());
        let mut out = vec![12];
        out.extend(block(&x));
        out
    }

    pub(crate) fn text(layer: u8, at: [i32; 2], h: i32, s: &str) -> Vec<u8> {
        let mut x = prefix(layer);
        x.extend(i32s(&[at[0], at[1], h]));
        x.extend([0, 0]);
        x.extend(0f64.to_le_bytes());
        x.push(0);
        x.extend(i32s(&[1_000]));
        x.resize(115, 0);
        x.extend(i32s(&[-1]));
        x.resize(230, 0);
        let mut out = vec![5];
        out.extend(block(&x));
        out.extend(string_block(s));
        out
    }

    pub(crate) fn text_turned(
        layer: u8,
        at: [i32; 2],
        h: i32,
        rotation: f64,
        mirrored: bool,
        s: &str,
    ) -> Vec<u8> {
        let mut x = prefix(layer);
        x.extend(i32s(&[at[0], at[1], h]));
        x.extend([0, 0]);
        x.extend(rotation.to_le_bytes());
        x.push(u8::from(mirrored));
        x.extend(i32s(&[1_000]));
        x.resize(115, 0);
        x.extend(i32s(&[-1]));
        x.resize(230, 0);
        let mut out = vec![5];
        out.extend(block(&x));
        out.extend(string_block(s));
        out
    }

    /// A pad: `layer`, place, size, hole, shape, plated, and an optional
    /// size-and-shape block (hole shape, slot length, hole rotation,
    /// rounded-rect percent).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pad(
        name: &str,
        layer: u8,
        at: [i32; 2],
        size: [i32; 2],
        hole: i32,
        shape: u8,
        plated: bool,
        sr6: Option<(u8, i32, f64, Option<u8>)>,
    ) -> Vec<u8> {
        let mut m = prefix(layer);
        m.extend(i32s(&[
            at[0], at[1], size[0], size[1], size[0], size[1], size[0], size[1], hole,
        ]));
        m.extend([shape, shape, shape]);
        m.extend(0f64.to_le_bytes());
        m.push(u8::from(plated));
        m.push(0);
        m.push(0);
        m.resize(120, 0);
        let mut out = vec![2];
        out.extend(string_block(name));
        out.extend(string_block(""));
        out.extend(string_block("|&|0"));
        out.extend(block(&[0]));
        out.extend(block(&m));
        match sr6 {
            None => out.extend(block(&[])),
            Some((hs, slot, rot, rr)) => {
                let mut s = vec![0u8; 596];
                s[262] = hs;
                s[263..267].copy_from_slice(&slot.to_le_bytes());
                s[267..275].copy_from_slice(&rot.to_le_bytes());
                if let Some(pct) = rr {
                    s[531] = 1;
                    s[532] = 9;
                    s[564] = pct;
                }
                out.extend(block(&s));
            }
        }
        out
    }

    #[test]
    fn primitives_parse_by_their_tables_and_refuse_a_cut() {
        let data = [
            string_block("R0402"),
            track(33, [0, 0], [10_000, 0], 1_000),
            arc(33, [0, 0], 5_000, 0.0, 90.0, 1_000),
            via([0, 0], 23_622, 11_811),
            region(
                37,
                "|KIND=0|V7_LAYER=TOPSOLDER",
                &[[0.0, 0.0], [10.0, 0.0], [0.0, 10.0], [10.0, 10.0]],
            ),
        ]
        .concat();
        let (name, p) = prims("R0402/Data", &data, &mut Text::default()).unwrap();
        assert_eq!(name, "R0402");
        assert_eq!(p.len(), 4);
        assert!(matches!(
            &p[0],
            Prim::Track {
                layer: 33,
                b: [10_000, 0],
                width: 1_000,
                ..
            }
        ));
        assert!(matches!(&p[1], Prim::Arc { radius: 5_000, .. }));
        assert!(matches!(&p[2], Prim::Via { hole: 11_811, .. }));
        assert!(matches!(&p[3], Prim::Region { outline, .. } if outline.len() == 4));
        let e = prims("R0402/Data", &data[..data.len() - 1], &mut Text::default())
            .err()
            .unwrap();
        assert_eq!(e.reason, "record");
    }

    fn one(p: Vec<u8>) -> Pad {
        let data = [string_block("F"), p].concat();
        let (_, prims) = prims("F/Data", &data, &mut Text::default()).unwrap();
        let Prim::Pad(pd) = &prims[0] else { panic!() };
        pd.pad("F", &mut Rounding::default(), &mut Noted::default())
            .unwrap()
    }

    /// A plated through pad: 1.6 mm round top and bottom, 1.2 mm mid,
    /// stack mode 1 (top-middle-bottom): its stack, not ignored (ryueda
    /// 22.B, #1402).
    #[test]
    fn a_pads_mid_and_bottom_sizes_are_its_stack_not_ignored() {
        let data = [
            string_block("F"),
            pad("1", 74, [0, 0], [629_921, 629_921], 393_700, 1, true, None),
        ]
        .concat();
        let (_, prims) = prims("F/Data", &data, &mut Text::default()).unwrap();
        let Prim::Pad(pd) = &prims[0] else { panic!() };
        let mut p = (**pd).clone();
        p.mid = [472_441, 472_441];
        p.stack = 1;
        let mut noted = Noted::default();
        let pad = p.pad("F", &mut Rounding::default(), &mut noted).unwrap();
        assert!(!noted.ignored.contains("pad.stack"), "{:?}", noted.ignored);
        let s = pad.stack.unwrap();
        assert_eq!(
            s.inner,
            Some(LayerPad {
                shape: PadShape::Circle,
                size: [1_200_000, 1_200_000]
            })
        );
        assert!(s.bottom.is_none(), "the bottom is the top's");
        // A 0 mid and bottom say none was given: no stack.
        p.mid = [0, 0];
        p.bottom = [0, 0];
        let pad = p
            .pad("F", &mut Rounding::default(), &mut Noted::default())
            .unwrap();
        assert!(pad.stack.is_none());
    }

    #[test]
    fn pads_map_their_layer_shape_and_hole() {
        let smd = one(pad("1", 1, [0, 0], [157_480, 236_220], 0, 2, true, None));
        assert_eq!(
            (smd.kind, smd.shape.clone()),
            (PadKind::Smd, PadShape::Rect)
        );
        assert_eq!(smd.size, [400_000, 600_000], "0.4 × 0.6 mm, each rounded");
        assert_eq!(smd.layers, ["copper.top", "mask.top", "paste.top"]);
        let tht = one(pad(
            "2",
            74,
            [0, 0],
            [787_400, 787_400],
            393_700,
            1,
            true,
            None,
        ));
        assert_eq!(
            (tht.kind, tht.shape.clone()),
            (PadKind::Through, PadShape::Circle)
        );
        assert_eq!(
            tht.drill,
            Some(Drill::Round {
                diameter_nm: 1_000_000,
                offset: [0, 0]
            })
        );
        let slot = one(pad(
            "3",
            74,
            [0, 0],
            [787_402, 1_181_102],
            393_700,
            1,
            true,
            Some((2, 787_402, 90.0, None)),
        ));
        assert_eq!(slot.shape, PadShape::Oval);
        assert_eq!(
            slot.drill,
            Some(Drill::Slot {
                size: [1_000_000, 2_000_000],
                offset: [0, 0]
            })
        );
        let rr = one(pad(
            "4",
            1,
            [0, 0],
            [393_700, 393_700],
            0,
            1,
            true,
            Some((0, 0, 0.0, Some(25))),
        ));
        assert_eq!(rr.shape, PadShape::Roundrect { ratio_ppm: 250_000 });
        let npth = one(pad(
            "",
            74,
            [0, 0],
            [393_700, 393_700],
            393_700,
            1,
            false,
            None,
        ));
        assert_eq!((npth.kind, npth.number.clone()), (PadKind::Npth, None));
        let data = [
            string_block("F"),
            pad(
                "5",
                74,
                [0, 0],
                [787_400, 787_400],
                393_700,
                1,
                true,
                Some((1, 0, 0.0, None)),
            ),
        ]
        .concat();
        let (_, p) = prims("F/Data", &data, &mut Text::default()).unwrap();
        let Prim::Pad(pd) = &p[0] else { panic!() };
        let e = pd
            .pad("F", &mut Rounding::default(), &mut Noted::default())
            .err()
            .unwrap();
        assert_eq!(e.code, Code::ImportUnsupported);
        assert_eq!(e.details["reason"], "square_hole");
    }

    #[test]
    fn a_via_in_a_numbered_pad_takes_its_number() {
        // gbpp's U2 (WSON-10): three vias in the exposed pad 11, which
        // Altium joins to the pad's net. Numberless, they were netless
        // copper shorted to GND (ryueda 11.F, round gate-altium-1). One
        // outside every pad stays numberless.
        let data = [
            string_block("WSON"),
            pad("1", 1, [-60_000, 0], [10_000, 30_000], 0, 2, true, None),
            pad("11", 1, [0, 0], [40_000, 90_000], 0, 2, true, None),
            via([0, 20_000], 21_000, 13_000),
            via([0, -20_000], 21_000, 13_000),
            via([200_000, 0], 21_000, 13_000),
        ]
        .concat();
        let (name, p) = prims("WSON/Data", &data, &mut Text::default()).unwrap();
        let raw = Raw {
            name,
            params: Props::default(),
            wide: Vec::new(),
            prims: p,
        };
        let (f, _) = to_footprint(
            &raw,
            &Mechanical::new(),
            &mut Rounding::default(),
            &mut Noted::default(),
        )
        .unwrap();
        let vias: Vec<Option<&str>> = f
            .pads
            .values()
            .filter(|p| p.kind == PadKind::Through)
            .map(|p| p.number.as_deref())
            .collect();
        assert_eq!(vias, [Some("11"), Some("11"), None]);
        // Their ring, (21,000 - 13,000) / 2 tenths of a µil, is the least.
        assert_eq!(least_ring(&f), Some(10_160));
    }

    #[test]
    fn a_footprint_maps_layers_fields_and_keepouts() {
        let data = [
            string_block("R0402"),
            pad("1", 1, [-196_850, 0], [196_850, 196_850], 0, 2, true, None),
            track(33, [0, 0], [100_000, 0], 10_000),
            text(33, [0, 0], 393_700, ".Designator"),
            region(56, "|KIND=0", &[[0.0, 0.0], [100_000.0, 0.0], [0.0, 100_000.0]]),
            track(71, [0, 0], [100_000, 0], 5_000),
            track(80, [0, 0], [100_000, 0], 5_000),
            body(69, "|MODELID={ABC}|MODEL.EMBED=TRUE|MODEL.3D.ROTZ=90|MODEL.3D.DZ=0mil|OVERALLHEIGHT=0.5mm"),
        ]
        .concat();
        let (name, p) = prims("R0402/Data", &data, &mut Text::default()).unwrap();
        let raw = Raw {
            name,
            params: Props::default(),
            wide: Vec::new(),
            prims: p,
        };
        let mech: Mechanical = [(15, "courtyard".to_owned())].into();
        let mut noted = Noted::default();
        let (f, bodies) = to_footprint(&raw, &mech, &mut Rounding::default(), &mut noted).unwrap();
        assert_eq!(f.pads.len(), 1);
        assert_eq!(f.mount, Mount::Smd);
        assert!(f.fields.reference.is_some());
        assert_eq!(f.keepouts.len(), 1);
        let layers: Vec<&str> = f.graphics.values().map(|g| g.layer.as_str()).collect();
        assert_eq!(layers, ["silk.top", "courtyard.top"]);
        assert_eq!(noted.unmapped.get(&80), Some(&1));
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].model_id, "{ABC}");
        assert_eq!(bodies[0].rotation_mdeg, [0, 0, 90_000]);
        assert_eq!(f.height_nm, Some(500_000));
        assert!(f.check().iter().all(|x| !x.is_error()), "{:?}", f.check());
    }

    /// Altium's text location is its box's corner, the lower left in the
    /// text's frame or the lower right when mirrored, turned by its
    /// rotation; ryueda's is the centre (#1685). A 1 mm string at the
    /// origin, plain at 0 on the top overlay and mirrored at 90 on the
    /// bottom overlay; and the designator field likewise.
    #[test]
    fn altium_text_is_centred_from_its_corner() {
        let data = [
            string_block("R0402"),
            pad("1", 1, [-196_850, 0], [196_850, 196_850], 0, 2, true, None),
            text_turned(33, [0, 0], 393_700, 0.0, false, "AB"),
            text_turned(34, [0, 0], 393_700, 90.0, true, "CD"),
            text_turned(33, [0, 0], 393_700, 0.0, false, ".Designator"),
        ]
        .concat();
        let (name, p) = prims("R0402/Data", &data, &mut Text::default()).unwrap();
        let raw = Raw {
            name,
            params: Props::default(),
            wide: Vec::new(),
            prims: p,
        };
        let mut noted = Noted::default();
        let (f, _) = to_footprint(
            &raw,
            &Mechanical::default(),
            &mut Rounding::default(),
            &mut noted,
        )
        .unwrap();
        let texts: Vec<(&str, [i64; 2], [i64; 2])> = f
            .graphics
            .values()
            .filter_map(|g| match &g.shape {
                Shape::Text {
                    text, at, size_nm, ..
                } => Some((text.as_str(), *at, *size_nm)),
                _ => None,
            })
            .collect();
        let half = |s: &str, size: [i64; 2]| crate::board::text::drawn_width(s, size[0]) / 2;
        let (_, ab, size) = texts.iter().find(|t| t.0 == "AB").copied().unwrap();
        assert_eq!(ab, [half("AB", size), 500_000], "AB: {texts:?}");
        // Mirrored and turned 90: R(90)·(-L/2, h/2) = (-h/2, -L/2).
        let (_, cd, size) = texts.iter().find(|t| t.0 == "CD").copied().unwrap();
        assert_eq!(cd, [-500_000, -half("CD", size)], "CD: {texts:?}");
        let r = f.fields.reference.as_ref().unwrap();
        // The designator's length is its reference's, unknown here: its
        // box is centred on the stand-in `REF**`'s length at least
        // upward, half its height off the corner.
        assert_eq!(r.at[1], 500_000, "{r:?}");
    }

    /// #1451: a region of KIND 1 on copper is a polygon cutout, a keepout
    /// of pours on its layer (limesdr-usb's parts carry hundreds); KIND 0
    /// is copper; another kind on copper is left out, noted.
    #[test]
    fn a_polygon_cutout_keeps_pours_out_and_isnt_copper() {
        let tri = [[0.0, 0.0], [100_000.0, 0.0], [0.0, 100_000.0]];
        let data = [
            string_block("C0402"),
            pad("1", 1, [-196_850, 0], [196_850, 196_850], 0, 2, true, None),
            region(1, "|KIND=0|V7_LAYER=TOP", &tri),
            region(1, "|KIND=1|V7_LAYER=TOP", &tri),
            region(32, "|KIND=1|V7_LAYER=BOTTOM", &tri),
            region(1, "|KIND=3|V7_LAYER=TOP", &tri),
        ]
        .concat();
        let (name, p) = prims("C0402/Data", &data, &mut Text::default()).unwrap();
        let raw = Raw {
            name,
            params: Props::default(),
            wide: Vec::new(),
            prims: p,
        };
        let mut noted = Noted::default();
        let (f, _) = to_footprint(
            &raw,
            &Mechanical::default(),
            &mut Rounding::default(),
            &mut noted,
        )
        .unwrap();
        let graphics: Vec<&str> = f.graphics.values().map(|g| g.layer.as_str()).collect();
        assert_eq!(graphics, ["copper.top"]);
        let keepouts: Vec<(&[Keep], &[String])> = f
            .keepouts
            .values()
            .map(|k| (k.keeps.as_slice(), k.layers.as_slice()))
            .collect();
        assert_eq!(
            keepouts,
            [
                (&[Keep::Pours][..], &["copper.top".to_owned()][..]),
                (&[Keep::Pours][..], &["copper.bottom".to_owned()][..]),
            ]
        );
        assert!(noted.ignored.contains("region.kind"), "{:?}", noted.ignored);
        assert!(f.check().iter().all(|x| !x.is_error()), "{:?}", f.check());
    }

    /// A whole `.PcbLib` around footprints' `Data`, with `Parameters`, and
    /// models (their ID, name and STEP text).
    pub(crate) fn library(
        fps: &[(&str, Vec<u8>, &str)],
        models: &[(&str, &str, &[u8])],
    ) -> Vec<u8> {
        let mut b = ryu_cfb::testing::Builder::default();
        let mut head = vec![27, 0, 0, 0, 27];
        head.extend_from_slice(b"PCB 6.0 Binary Library File");
        head.extend_from_slice(&5.01f64.to_le_bytes());
        head.extend(string_block("ABCDEFGH"));
        b.stream("FileHeader", &head);
        let mut data = params_block("|KIND=Protel_Advanced_PCB_Library");
        data.extend((fps.len() as u32).to_le_bytes());
        for (name, ..) in fps {
            data.extend(string_block(name));
        }
        b.stream("Library/Data", &data);
        for (name, prims, params) in fps {
            let mut d = string_block(name);
            d.extend_from_slice(prims);
            b.stream(&format!("{name}/Data"), &d);
            b.stream(&format!("{name}/Parameters"), &params_block(params));
        }
        let mut mdata = Vec::new();
        for (i, (id, name, step)) in models.iter().enumerate() {
            let rec = format!("EMBED=TRUE|ID={id}|NAME={name}|ROTX=0|ROTY=0|ROTZ=0|DZ=0");
            let mut t = rec.into_bytes();
            t.push(0);
            mdata.extend((t.len() as u32).to_le_bytes());
            mdata.extend(t);
            b.stream(
                &format!("Library/Models/{i}"),
                &miniz_oxide::deflate::compress_to_vec_zlib(step, 6),
            );
        }
        if !models.is_empty() {
            b.stream(
                "Library/Models/Header",
                &(models.len() as u32).to_le_bytes(),
            );
            b.stream("Library/Models/Data", &mdata);
        }
        b.build()
    }

    #[test]
    fn a_pcblib_lists_its_footprints_with_their_parameters_and_models() {
        let step = include_bytes!("../../tests/data/models/box_1x2x3.step");
        let bytes = library(
            &[
                (
                    "R0402",
                    track(33, [0, 0], [100_000, 0], 10_000),
                    "|PATTERN=R0402|HEIGHT=15.748mil|DESCRIPTION=0402 resistor",
                ),
                (
                    "SOT-23",
                    body(69, "|MODELID={M1}|MODEL.EMBED=TRUE|MODEL.3D.ROTZ=90"),
                    "|PATTERN=SOT-23",
                ),
            ],
            &[("{M1}", "box_1x2x3.step", step)],
        );
        let lib = read(&bytes).unwrap();
        let names: Vec<&str> = lib.footprints.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["R0402", "SOT-23"]);
        let mut r = Rounding::default();
        let (f, _) = to_footprint(
            &lib.footprints[0],
            &Mechanical::new(),
            &mut r,
            &mut Noted::default(),
        )
        .unwrap();
        assert_eq!(f.height_nm, Some(400_000));
        assert_eq!(f.description, "0402 resistor");
        let (_, bodies) = to_footprint(
            &lib.footprints[1],
            &Mechanical::new(),
            &mut r,
            &mut Noted::default(),
        )
        .unwrap();
        assert_eq!(bodies[0].rotation_mdeg, [0, 0, 90_000]);
        assert_eq!(lib.models["{M1}"].name, "box_1x2x3.step");
        assert_eq!(lib.model_bytes("{m1}").unwrap().unwrap(), step);
        assert!(lib.model_bytes("{NONE}").is_none());
        let mut not = bytes.clone();
        let at = not
            .windows(27)
            .position(|w| w == b"PCB 6.0 Binary Library File")
            .unwrap();
        not[at] = b'X';
        assert_eq!(read(&not).err().unwrap().reason, "not_compound");
    }

    #[test]
    fn lengths_with_units() {
        let mut r = Rounding::default();
        assert_eq!(
            length_text("15.748mil", &mut r),
            Some(400_000),
            "399,999.2 nm: 0.4 mm"
        );
        assert_eq!(
            length_text("125.9843mil", &mut r),
            Some(3_200_000),
            "3,200,001.2 nm: 3.2 mm"
        );
        assert_eq!(length_text("3.2mm", &mut r), Some(3_200_000));
        assert_eq!(length_text("39370", &mut r), Some(100_000));
    }
}
