//! `.PcbDoc`: Altium's board documents, read into their records.
//!
//! The container (AltiumSharp `PcbDocReader.cs` 11–15, 87–102, 212–564,
//! 818–1101, 1513–1561, MIT; observed in the nine binary PcbDocs of the
//! pinned projects and AltiumSharp's `TestData`): one storage per object
//! kind, each a `Header` (not trusted) and a `Data` stream of
//!
//! - property records (`Board6`, `Nets6`, `Classes6`, `Components6`,
//!   `Polygons6`, `DifferentialPairs6`, `Models`), each a u32 length and
//!   `|KEY=VALUE|…` text, the record's index the id primitives use;
//! - `Rules6` and `Dimensions6`: a u16 leader before each such record;
//! - binary primitives (`Arcs6` 1, `Pads6` 2, `Vias6` 3, `Tracks6` 4,
//!   `Texts6` 5, `Fills6` 6, `Regions6` 11, `ComponentBodies6` 12): a u8
//!   object id and a PcbLib footprint's blocks, with no name first; each
//!   block's prefix names its net, polygon and component by index;
//! - `ShapeBasedRegions6`: u8 type, u32 length, the region with exact
//!   arcs (37-byte vertices);
//! - `WideStrings6`: u32 index, u32 length, UTF-16LE text.
//!
//! The `Texts` storage (no `6`) holds an old version's warning and is
//! ignored, as is every storage not named here.

use super::Bad;
use super::pcblib::{self, Prefix, Prim};
use super::records::{self, Cursor, Props, Text};
use std::collections::BTreeMap;

/// A vertex of a shape-based region: a point, or an arc to the next.
#[derive(Clone, Debug, PartialEq)]
pub struct Vertex {
    pub arc: bool,
    pub at: [i32; 2],
    pub centre: [i32; 2],
    pub radius: i32,
    pub start: f64,
    pub end: f64,
}

/// A shape-based region: its prefix, properties and outline (holes are
/// counted, not kept).
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeRegion {
    pub prefix: Prefix,
    pub params: Props,
    pub outline: Vec<Vertex>,
    pub holes: usize,
}

/// A board document, read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PcbDoc {
    pub board: Props,
    pub nets: Vec<Props>,
    pub classes: Vec<Props>,
    pub components: Vec<Props>,
    pub polygons: Vec<Props>,
    pub pairs: Vec<Props>,
    pub rules: Vec<Props>,
    pub dimensions: Vec<Props>,
    pub models: Vec<Props>,
    /// Every primitive, by storage then record order: its storage's name,
    /// its index there, its prefix and itself.
    pub prims: Vec<(&'static str, usize, Prefix, Prim)>,
    pub shape_regions: Vec<ShapeRegion>,
    pub wide: BTreeMap<u32, String>,
    /// The embedded models' zlib streams (`Models/<n>`), by index.
    pub model_streams: BTreeMap<usize, Vec<u8>>,
    pub text: Text,
    /// The project's parameters by lowercase name, which special strings
    /// read (`.Rev`; #2330). The file holds none: the project sets them.
    pub parameters: BTreeMap<String, String>,
}

/// The primitive storages and their object ids.
const PRIMS: [(&str, u8); 8] = [
    ("Arcs6", 1),
    ("Pads6", 2),
    ("Vias6", 3),
    ("Tracks6", 4),
    ("Texts6", 5),
    ("Fills6", 6),
    ("Regions6", 11),
    ("ComponentBodies6", 12),
];

/// A storage's `Data`, or nothing when the file lacks it.
fn data(c: &ryu_cfb::Cfb, storage: &str) -> Result<Option<(String, Vec<u8>)>, Bad> {
    let name = format!("{storage}/Data");
    if c.find(&name).is_none() {
        return Ok(None);
    }
    Ok(Some((name.clone(), super::stream(c, &name)?)))
}

/// A storage's property records.
fn props_of(c: &ryu_cfb::Cfb, storage: &str, text: &mut Text) -> Result<Vec<Props>, Bad> {
    let Some((name, bytes)) = data(c, storage)? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for r in records::records(&name, &bytes)? {
        if r.binary {
            return Err(Bad::new(
                &name,
                r.at,
                "record",
                "a binary record among properties",
            ));
        }
        out.push(records::props(&name, r.at, r.bytes, text)?);
    }
    Ok(out)
}

/// `Rules6`'s framing: a u16 leader, then a property record.
fn led_of(c: &ryu_cfb::Cfb, storage: &str, text: &mut Text) -> Result<Vec<Props>, Bad> {
    let Some((name, bytes)) = data(c, storage)? else {
        return Ok(Vec::new());
    };
    let mut cur = Cursor::new(&name, &bytes, 0);
    let mut out = Vec::new();
    while !cur.done() {
        cur.u16()?;
        let len = (cur.u32()? & 0x00FF_FFFF) as usize;
        let at = cur.at;
        let b = cur.take(len)?;
        out.push(records::props(&name, at, b, text)?);
    }
    Ok(out)
}

/// `ShapeBasedRegions6`.
fn shape_regions(c: &ryu_cfb::Cfb, text: &mut Text) -> Result<Vec<ShapeRegion>, Bad> {
    let Some((name, bytes)) = data(c, "ShapeBasedRegions6")? else {
        return Ok(Vec::new());
    };
    let mut cur = Cursor::new(&name, &bytes, 0);
    let mut out = Vec::new();
    while !cur.done() {
        let id = cur.u8()?;
        if id != 11 {
            return Err(cur.bad(format!("object {id} among shape-based regions")));
        }
        let len = cur.u32()? as usize;
        let base = cur.at;
        let body = cur.take(len)?;
        let mut b = Cursor::new(&name, body, base);
        let head = b.take(18)?;
        let prefix = pcblib::prefix_of(head);
        let holes = usize::from(u16::from_le_bytes([head[14], head[15]]));
        let plen = b.u32()? as usize;
        let pat = b.at;
        let pbytes = b.take(plen)?;
        let params = records::props(&name, base + pat, pbytes, text)?;
        if b.bytes.get(b.at) == Some(&0) && b.bytes.len() - b.at >= 4 {
            // An extra NUL some writers leave (AltiumSharp `PcbDocReader.cs`
            // 1060–1066) when what follows can't be a count without it.
            let n = u32::from_le_bytes(b.bytes[b.at..b.at + 4].try_into().expect("4"));
            if (n as usize + 1) * 37 > b.bytes.len() - b.at {
                b.at += 1;
            }
        }
        let n = b.u32()? as usize;
        if (n + 1).saturating_mul(37) > b.bytes.len() - b.at {
            return Err(b.bad(format!("{n} vertices in a region too short for them")));
        }
        let mut outline = Vec::with_capacity(n + 1);
        for _ in 0..=n {
            outline.push(Vertex {
                arc: b.u8()? != 0,
                at: [b.i32()?, b.i32()?],
                centre: [b.i32()?, b.i32()?],
                radius: b.i32()?,
                start: b.f64()?,
                end: b.f64()?,
            });
        }
        out.push(ShapeRegion {
            prefix,
            params,
            outline,
            holes,
        });
    }
    Ok(out)
}

/// `WideStrings6`: index, byte length, UTF-16LE.
fn wide(c: &ryu_cfb::Cfb) -> Result<BTreeMap<u32, String>, Bad> {
    let Some((name, bytes)) = data(c, "WideStrings6")? else {
        return Ok(BTreeMap::new());
    };
    let mut cur = Cursor::new(&name, &bytes, 0);
    let mut out = BTreeMap::new();
    while !cur.done() {
        let i = cur.u32()?;
        let len = cur.u32()? as usize;
        let at = cur.at;
        // An empty text is written with a length of 2 and no bytes
        // (observed in five of the nine pinned PcbDocs): what follows is
        // the next record, not a NUL.
        if len == 2 && cur.bytes.get(at..at + 2) != Some(&[0, 0][..]) {
            out.insert(i, String::new());
            continue;
        }
        let b = cur.take(len)?;
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|&u| u != 0)
            .collect();
        let s = String::from_utf16(&units)
            .map_err(|_| Bad::new(&name, at, "text", "UTF-16 that doesn't decode"))?;
        out.insert(i, s);
    }
    Ok(out)
}

/// A `.PcbDoc` from its bytes.
pub fn read(bytes: &[u8]) -> Result<PcbDoc, Bad> {
    let c = ryu_cfb::Cfb::parse(bytes).map_err(|e| super::cfb_bad(&e, ""))?;
    let mut text = Text::default();
    let board = props_of(&c, "Board6", &mut text)?;
    let Some(board) = board.into_iter().next() else {
        return Err(Bad::new(
            "Board6/Data",
            0,
            "not_compound",
            "not a board: no Board6",
        ));
    };
    let mut d = PcbDoc {
        board,
        nets: props_of(&c, "Nets6", &mut text)?,
        classes: props_of(&c, "Classes6", &mut text)?,
        components: props_of(&c, "Components6", &mut text)?,
        polygons: props_of(&c, "Polygons6", &mut text)?,
        pairs: props_of(&c, "DifferentialPairs6", &mut text)?,
        rules: led_of(&c, "Rules6", &mut text)?,
        dimensions: led_of(&c, "Dimensions6", &mut text)?,
        models: props_of(&c, "Models", &mut text)?,
        ..PcbDoc::default()
    };
    for (storage, want) in PRIMS {
        let Some((name, bytes)) = data(&c, storage)? else {
            continue;
        };
        let mut cur = Cursor::new(&name, &bytes, 0);
        let mut i = 0;
        while !cur.done() {
            let id_at = cur.at;
            let id = cur.u8()?;
            if id != want {
                return Err(Bad::new(
                    &name,
                    id_at,
                    "object",
                    format!("object {id} in {storage}, which holds {want}"),
                ));
            }
            let (prefix, p) = pcblib::prim(id, id_at, &mut cur, &mut text)?;
            d.prims.push((storage, i, prefix, p));
            i += 1;
        }
    }
    d.shape_regions = shape_regions(&c, &mut text)?;
    d.wide = wide(&c)?;
    for i in 0..d.models.len() {
        let name = format!("Models/{i}");
        if c.find(&name).is_some() {
            d.model_streams.insert(i, super::stream(&c, &name)?);
        }
    }
    // Every index a primitive names must be there (0xFFFE, a plane's
    // edge, names no polygon).
    for (storage, i, p, _) in &d.prims {
        let bad = |what: &str, v: u16| {
            Bad::new(
                &format!("{storage}/Data"),
                *i,
                "index",
                format!("record {i} names {what} {v}, which isn't there"),
            )
        };
        if let Some(n) = p.net
            && usize::from(n) >= d.nets.len()
        {
            return Err(bad("net", n));
        }
        if let Some(n) = p.polygon
            && n != 0xFFFE
            && usize::from(n) >= d.polygons.len()
        {
            return Err(bad("polygon", n));
        }
        if let Some(n) = p.component
            && usize::from(n) >= d.components.len()
        {
            return Err(bad("component", n));
        }
    }
    d.text = text;
    Ok(d)
}

/// A length in a property's text: `<n>mil`, `<n>mm`, or raw units; a
/// comma decimal (LimeSDR's `5,01`) read as a point. Raw units
/// (1/10,000 mil), `None` when unreadable.
pub fn length(v: &str) -> Option<i64> {
    let v = v.trim().replace(',', ".");
    let (num, scale) = if let Some(n) = v.strip_suffix("mil") {
        (n, 10_000.0)
    } else if let Some(n) = v.strip_suffix("mm") {
        (n, 10_000.0 / 0.0254)
    } else {
        (v.as_str(), 1.0)
    };
    let x: f64 = num.trim().parse().ok()?;
    let r = (x * scale).round_ties_even();
    (r.is_finite() && r.abs() < 9.0e15).then_some(r as i64)
}

/// A real in a property's text (Delphi's exponent form, a comma decimal).
pub fn real(v: &str) -> Option<f64> {
    v.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::altium::schlib::text_record;

    /// A property storage's `Data`.
    pub fn props_data(recs: &[&str]) -> Vec<u8> {
        recs.iter()
            .flat_map(|r| text_record(r.as_bytes()))
            .collect()
    }

    /// `Rules6`'s `Data`.
    pub fn led_data(recs: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for r in recs {
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend(text_record(r.as_bytes()));
        }
        out
    }

    /// A primitive block with its prefix: layer, net, polygon, component.
    pub fn prefixed(layer: u8, net: u16, poly: u16, comp: u16, len: usize) -> Vec<u8> {
        let mut b = vec![0u8; len];
        b[0] = layer;
        b[1..3].copy_from_slice(&0x000Cu16.to_le_bytes());
        b[3..5].copy_from_slice(&net.to_le_bytes());
        b[5..7].copy_from_slice(&poly.to_le_bytes());
        b[7..9].copy_from_slice(&comp.to_le_bytes());
        b[9..13].copy_from_slice(&[0xFF; 4]);
        b
    }

    /// A track primitive (object 4) framed.
    pub fn track(layer: u8, net: u16, a: [i32; 2], b: [i32; 2], w: i32) -> Vec<u8> {
        let mut blk = prefixed(layer, net, 0xFFFF, 0xFFFF, 49);
        blk[13..17].copy_from_slice(&a[0].to_le_bytes());
        blk[17..21].copy_from_slice(&a[1].to_le_bytes());
        blk[21..25].copy_from_slice(&b[0].to_le_bytes());
        blk[25..29].copy_from_slice(&b[1].to_le_bytes());
        blk[29..33].copy_from_slice(&w.to_le_bytes());
        let mut out = vec![4u8];
        out.extend_from_slice(&(blk.len() as u32).to_le_bytes());
        out.extend(blk);
        out
    }

    /// A via (object 3) on `net` at `c`, spanning `span`.
    pub fn via(net: u16, c: [i32; 2], diameter: i32, hole: i32, span: [u8; 2]) -> Vec<u8> {
        let mut blk = prefixed(74, net, 0xFFFF, 0xFFFF, 209);
        blk[13..17].copy_from_slice(&c[0].to_le_bytes());
        blk[17..21].copy_from_slice(&c[1].to_le_bytes());
        blk[21..25].copy_from_slice(&diameter.to_le_bytes());
        blk[25..29].copy_from_slice(&hole.to_le_bytes());
        blk[29] = span[0];
        blk[30] = span[1];
        let mut out = vec![3u8];
        out.extend_from_slice(&(blk.len() as u32).to_le_bytes());
        out.extend(blk);
        out
    }

    /// A via as long as LimeSDR's, its stack's bytes at the offsets
    /// `pcblib` reads (ryueda 22.B).
    #[allow(clippy::too_many_arguments)]
    pub fn via_stacked(
        net: u16,
        c: [i32; 2],
        diameter: i32,
        hole: i32,
        span: [u8; 2],
        mode: u8,
        diameters: [i32; 32],
        removed: [bool; 32],
    ) -> Vec<u8> {
        let mut blk = prefixed(74, net, 0xFFFF, 0xFFFF, 308);
        blk[13..17].copy_from_slice(&c[0].to_le_bytes());
        blk[17..21].copy_from_slice(&c[1].to_le_bytes());
        blk[21..25].copy_from_slice(&diameter.to_le_bytes());
        blk[25..29].copy_from_slice(&hole.to_le_bytes());
        blk[29] = span[0];
        blk[30] = span[1];
        blk[74] = mode;
        for k in 0..32 {
            blk[75 + 4 * k..79 + 4 * k].copy_from_slice(&diameters[k].to_le_bytes());
            blk[209 + k] = u8::from(removed[k]);
        }
        let mut out = vec![3u8];
        out.extend_from_slice(&(blk.len() as u32).to_le_bytes());
        out.extend(blk);
        out
    }

    /// A text primitive (object 5) of component `comp`: a designator
    /// (or a comment) at `at` saying `text`.
    pub fn text(layer: u8, comp: u16, at: [i32; 2], text: &str, designator: bool) -> Vec<u8> {
        let mut blk = prefixed(layer, 0xFFFF, 0xFFFF, comp, 252);
        blk[13..17].copy_from_slice(&at[0].to_le_bytes());
        blk[17..21].copy_from_slice(&at[1].to_le_bytes());
        blk[21..25].copy_from_slice(&600_000i32.to_le_bytes());
        blk[if designator { 41 } else { 40 }] = 1;
        blk[115..119].copy_from_slice(&(-1i32).to_le_bytes());
        let mut out = vec![5u8];
        out.extend_from_slice(&(blk.len() as u32).to_le_bytes());
        out.extend(blk);
        let mut sb = vec![text.len() as u8];
        sb.extend_from_slice(text.as_bytes());
        out.extend_from_slice(&(sb.len() as u32).to_le_bytes());
        out.extend(sb);
        out
    }

    /// A Board6 record: a `w` × `h` mil rectangle from the origin, two
    /// copper layers.
    pub fn board6(w: i64, h: i64) -> String {
        format!(
            "|LAYER1NEXT=32|KIND0=0|VX0=0mil|VY0=0mil|KIND1=0|VX1={w}mil|VY1=0mil|KIND2=0|VX2={w}mil|VY2={h}mil|KIND3=0|VX3=0mil|VY3={h}mil|KIND4=0|VX4=0mil|VY4=0mil"
        )
    }

    /// `WideStrings6`' `Data`.
    pub fn wide_data(texts: &[(u32, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (i, t) in texts {
            let units: Vec<u8> = t
                .encode_utf16()
                .chain([0])
                .flat_map(|u| u.to_le_bytes())
                .collect();
            out.extend_from_slice(&i.to_le_bytes());
            out.extend_from_slice(&(units.len() as u32).to_le_bytes());
            out.extend(units);
        }
        out
    }

    fn board(tracks: &[u8]) -> Vec<u8> {
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream("Board6/Data", &props_data(&["|LAYER1NAME=Top Layer"]));
        b.stream("Nets6/Data", &props_data(&["|NAME=GND", "|NAME=SIG"]));
        b.stream(
            "Components6/Data",
            &props_data(&["|PATTERN=R0402|SOURCEDESIGNATOR=R1"]),
        );
        b.stream("Tracks6/Data", tracks);
        b.stream(
            "Rules6/Data",
            &led_data(&["|RULEKIND=Clearance|NAME=Clearance|GAP=6mil|SCOPE1EXPRESSION=All"]),
        );
        let mut w = wide_data(&[(0, "TP1")]);
        // An empty text as Altium writes it: length 2, no bytes.
        w.extend_from_slice(&1u32.to_le_bytes());
        w.extend_from_slice(&2u32.to_le_bytes());
        w.extend(wide_data(&[(2, "R1")]));
        b.stream("WideStrings6/Data", &w);
        b.stream("Texts/Data", &[5, 0, 0]);
        b.build()
    }

    #[test]
    fn a_board_reads_its_storages_and_indices() {
        let d = read(&board(&track(1, 1, [0, 0], [10_000, 0], 1_000))).unwrap();
        assert_eq!(d.nets.len(), 2);
        assert_eq!(d.prims.len(), 1);
        let (storage, i, p, prim) = &d.prims[0];
        assert_eq!((*storage, *i), ("Tracks6", 0));
        assert_eq!(p.net, Some(1));
        assert_eq!(p.component, None);
        assert!(matches!(prim, Prim::Track { width: 1_000, .. }));
        assert_eq!(d.rules[0].get("RULEKIND"), Some("Clearance"));
        assert_eq!(d.wide[&0], "TP1");
        assert_eq!(d.wide[&1], "");
        assert_eq!(d.wide[&2], "R1");
    }

    #[test]
    fn a_bad_index_or_object_is_refused() {
        let e = read(&board(&track(1, 5, [0, 0], [1, 0], 1))).unwrap_err();
        assert_eq!(e.reason, "index");
        let mut t = track(1, 0, [0, 0], [1, 0], 1);
        t[0] = 1;
        assert_eq!(read(&board(&t)).unwrap_err().reason, "object");
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream("Nets6/Data", &props_data(&["|NAME=GND"]));
        assert_eq!(read(&b.build()).unwrap_err().reason, "not_compound");
    }

    #[test]
    fn lengths_read_mils_millimetres_raw_and_commas() {
        assert_eq!(length("10mil"), Some(100_000));
        assert_eq!(length(" 1181.1024mil"), Some(11_811_024));
        assert_eq!(length("1mm"), Some(393_701));
        assert_eq!(length("78740"), Some(78_740));
        assert_eq!(length("0,5mil"), Some(5_000));
        assert_eq!(length("x"), None);
        assert_eq!(real(" 9.00000000000000E+0001"), Some(90.0));
        assert_eq!(real("5,01"), Some(5.01));
    }
}
