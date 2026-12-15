//! `.SchDot`: Altium's sheet templates, read into a title-block template
//! (plan 18.A). A template is a SchDoc container; its graphic records are
//! the block (13 lines, 14 rectangles, 6 polylines, 4 labels, 28 text
//! frames, 30 images), images' bytes in the `Storage` stream (AltiumSharp
//! `SchDocReader.ReadStorage`, MIT: a header record, then per image a
//! binary record of 0xD0, a Pascal file name, a u32 length and zlib
//! data, as `PinFrac`'s entries are framed).

use super::Bad;
use super::records::{self, Cursor, Props};
use super::sch;
use super::units::{self, Rounding};
use crate::error::Code;
use crate::import::model::Note;
use crate::title_block::{Align, Cell, Drawing, Fit, Image, Line, LineWeight, Shape, TextWeight};
use std::collections::BTreeMap;

/// What a template's text reads for Altium's special strings.
pub fn field(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "title" => "{title}".into(),
        "documentnumber" => "{number}".into(),
        "revision" => "{revision}".into(),
        "date" => "{date}".into(),
        "currentdate" => "{output_date}".into(),
        "sheetsize" => "{paper}".into(),
        // Altium numbers sheets through the document, as `{page}` does
        // (`{sheet}` is a sheet's name here).
        "sheetnumber" => "{page}".into(),
        "sheettotal" => "{pages}".into(),
        "companyname" | "organization" => "{organisation}".into(),
        other => format!("{{{}}}", property(other)),
    }
}

/// An Altium parameter's name as a property: lowercase, every other
/// character `_` (`Drawn By` → `drawn_by`), never starting with a digit.
pub fn property(name: &str) -> String {
    let mut s: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if s.is_empty() || s.as_bytes()[0].is_ascii_digit() {
        s.insert(0, '_');
    }
    s.truncate(63);
    s
}

/// An Altium sheet parameter's name as the property the title fields
/// read (plan 18.A): `DocumentNumber` → `doc_number`, `Revision` → `rev`,
/// `CompanyName` → `organisation`, `Title` → `title`, `Date` → `date`;
/// others by [`property`].
pub fn sheet_property(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "documentnumber" => "doc_number".into(),
        "revision" => "rev".into(),
        "companyname" | "organization" => "organisation".into(),
        other => property(other),
    }
}

/// Altium label text as a template: each `=Name` word a field, braces
/// doubled, the rest as written.
pub fn text_of(s: &str) -> String {
    let mut out = String::new();
    for (i, word) in s.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        match word.strip_prefix('=').filter(|w| !w.is_empty()) {
            Some(name) => out.push_str(&field(name)),
            None => out.push_str(&word.replace('{', "{{").replace('}', "}}")),
        }
    }
    out
}

/// `Storage`'s images by file name (as the image records name them).
pub fn storage(c: &ryu_cfb::Cfb) -> Result<BTreeMap<String, Vec<u8>>, Bad> {
    let mut out = BTreeMap::new();
    if c.find("Storage").is_none() {
        return Ok(out);
    }
    let bytes = super::stream(c, "Storage")?;
    for r in records::records("Storage", &bytes)?
        .iter()
        .filter(|r| r.binary)
    {
        let mut cur = Cursor::new("Storage", r.bytes, r.at + 4);
        if cur.u8()? != 0xD0 {
            return Err(cur.bad("a storage entry doesn't start with 0xD0"));
        }
        let name = cur.pstr()?;
        let len = cur.u32()? as usize;
        let packed = cur.take(len)?;
        out.insert(name, super::inflate("Storage", packed, 16 << 20)?);
    }
    Ok(out)
}

/// An uncompressed 24- or 32-bit BMP as PNG, or `None`.
pub fn bmp_to_png(b: &[u8]) -> Option<Vec<u8>> {
    let u32le = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let i32le = |i: usize| Some(i32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    if b.get(..2)? != b"BM" {
        return None;
    }
    let off = u32le(10)? as usize;
    let w = i32le(18)?;
    let h = i32le(22)?;
    let bpp = u16::from_le_bytes(b.get(28..30)?.try_into().ok()?);
    let comp = u32le(30)?;
    if w <= 0
        || h == 0
        || !(bpp == 24 || bpp == 32)
        || comp != 0
        || w > 4096
        || h.unsigned_abs() > 4096
    {
        return None;
    }
    let (w, top_down, hh) = (w as u32, h < 0, h.unsigned_abs());
    let step = usize::from(bpp / 8);
    let row = (w as usize * step).div_ceil(4) * 4;
    let mut px = resvg::tiny_skia::Pixmap::new(w, hh)?;
    for y in 0..hh {
        let src_row = if top_down { y } else { hh - 1 - y } as usize;
        for x in 0..w as usize {
            let i = off + src_row * row + x * step;
            let (bl, g, r) = (*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?);
            let a = if step == 4 { *b.get(i + 3)? } else { 255 };
            let c = resvg::tiny_skia::ColorU8::from_rgba(r, g, bl, a).premultiply();
            px.pixels_mut()[(y * w) as usize + x] = c;
        }
    }
    px.encode_png().ok()
}

/// An Altium colour (BGR in an integer) as `#rrggbb`.
fn colour(c: i64) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        c & 255,
        (c >> 8) & 255,
        (c >> 16) & 255
    )
}

/// A `.SchDot` read: its block, its PNG logos by the file name the
/// template gives them (`<id>-logo-<n>.png`), and notes.
pub struct Read {
    pub block: Drawing,
    pub logos: Vec<(String, Vec<u8>)>,
    pub notes: Vec<Note>,
}

/// One graphic, in nanometres on the sheet, before the block's origin is
/// taken off.
enum Raw {
    Line(Vec<[i64; 2]>, LineWeight),
    Fill(Vec<[i64; 2]>, String),
    Text {
        at: [i64; 2],
        corner: Option<[i64; 2]>,
        text: String,
        size: i64,
        semibold: bool,
        align: Align,
    },
    Image([i64; 4], Vec<u8>),
}

/// The template in `bytes` (`source` names it in notes), its logos named
/// for `id`.
pub fn read(bytes: &[u8], id: &str, source: &str) -> Result<Read, Bad> {
    let c = ryu_cfb::Cfb::parse(bytes).map_err(|e| super::cfb_bad(&e, ""))?;
    let doc = sch::read_cfb(&c)?;
    let store = storage(&c)?;
    let mut notes = Vec::new();
    let mut r = Rounding::default();
    let pt = |p: &Props, key: &str, r: &mut Rounding| {
        let [x, y] = sch::raw_point(p, key);
        [units::nm(x, r), units::nm(y, r)]
    };
    let font = |p: &Props| -> (i64, bool) {
        let id = p.int("FontID").max(1);
        let pts = doc.fonts.get(&id).copied().unwrap_or(10).clamp(1, 100);
        let sheet = &doc.recs[0].props;
        let bold = sheet.yes(&format!("Bold{id}"));
        // A point is 25.4 / 72 mm.
        let size = (pts * 25_400_000 / 72)
            .clamp(crate::title_block::MIN_TEXT, crate::title_block::MAX_TEXT);
        (size, bold)
    };
    let mut raw: Vec<Raw> = Vec::new();
    for (i, rec) in doc.recs.iter().enumerate().skip(1) {
        if rec.owner.unwrap_or(0) != 0 {
            continue;
        }
        let p = &rec.props;
        let item = format!("record {i}");
        match rec.kind {
            13 => {
                let w = match p.int("LineWidth") {
                    0 => LineWeight::Thin,
                    1 => LineWeight::Normal,
                    _ => LineWeight::Heavy,
                };
                raw.push(Raw::Line(
                    vec![pt(p, "Location", &mut r), pt(p, "Corner", &mut r)],
                    w,
                ));
            }
            14 => {
                let a = pt(p, "Location", &mut r);
                let b = pt(p, "Corner", &mut r);
                let ring = vec![a, [b[0], a[1]], b, [a[0], b[1]], a];
                if p.yes("IsSolid") {
                    raw.push(Raw::Fill(ring.clone(), colour(p.int("AreaColor"))));
                }
                raw.push(Raw::Line(ring, LineWeight::Normal));
            }
            6 => {
                let n = p.int("LocationCount").clamp(0, 10_000);
                let pts: Vec<[i64; 2]> = (1..=n)
                    .map(|k| {
                        let x = units::sch(
                            p.int(&format!("X{k}")),
                            p.int(&format!("X{k}_Frac")),
                            &mut r,
                        );
                        let y = units::sch(
                            p.int(&format!("Y{k}")),
                            p.int(&format!("Y{k}_Frac")),
                            &mut r,
                        );
                        [x, y]
                    })
                    .collect();
                if pts.len() >= 2 {
                    raw.push(Raw::Line(pts, LineWeight::Normal));
                }
            }
            4 | 28 => {
                let text = p.get("Text").unwrap_or_default().to_owned();
                if text.is_empty() {
                    continue;
                }
                if p.int("Orientation") != 0 {
                    notes.push(Note::warning(
                        Code::TitleBlockImageUnsupported,
                        source,
                        &item,
                        "a turned label is left out of the title block",
                    ));
                    continue;
                }
                let first = text.split("~1").next().unwrap_or_default();
                if first.len() != text.len() {
                    notes.push(Note::warning(
                        Code::TitleBlockImageUnsupported,
                        source,
                        &item,
                        "a text frame's lines after its first are left out",
                    ));
                }
                let (size, semibold) = font(p);
                let align = match p.int(if rec.kind == 28 {
                    "Alignment"
                } else {
                    "Justification"
                }) {
                    1 => Align::Centre,
                    2 => Align::Right,
                    _ => Align::Left,
                };
                raw.push(Raw::Text {
                    at: pt(p, "Location", &mut r),
                    corner: (rec.kind == 28).then(|| pt(p, "Corner", &mut r)),
                    text: text_of(first),
                    size,
                    semibold,
                    align,
                });
            }
            30 => {
                let a = pt(p, "Location", &mut r);
                let b = pt(p, "Corner", &mut r);
                let file = p.get("FileName").unwrap_or_default().to_owned();
                let bytes = p.yes("EmbedImage").then(|| store.get(&file)).flatten();
                let png = match bytes {
                    Some(b) if b.starts_with(b"\x89PNG") => Some(b.clone()),
                    Some(b) if b.starts_with(b"BM") => bmp_to_png(b),
                    _ => None,
                };
                match png {
                    Some(png) => raw.push(Raw::Image(
                        [
                            a[0].min(b[0]),
                            a[1].min(b[1]),
                            a[0].max(b[0]),
                            a[1].max(b[1]),
                        ],
                        png,
                    )),
                    None => notes.push(Note::warning(
                        Code::TitleBlockImageUnsupported,
                        source,
                        &item,
                        &format!("image {file} is left out: an embedded PNG or BMP is read"),
                    )),
                }
            }
            _ => {}
        }
    }
    // The block: the box of every point, its lower left the origin.
    let mut pts: Vec<[i64; 2]> = Vec::new();
    for g in &raw {
        match g {
            Raw::Line(p, _) | Raw::Fill(p, _) => pts.extend(p),
            Raw::Text { at, corner, .. } => {
                pts.push(*at);
                pts.extend(corner);
            }
            Raw::Image(r, _) => pts.extend([[r[0], r[1]], [r[2], r[3]]]),
        }
    }
    let x0 = pts.iter().map(|p| p[0]).min().unwrap_or(0);
    let y0 = pts.iter().map(|p| p[1]).min().unwrap_or(0);
    let x1 = pts.iter().map(|p| p[0]).max().unwrap_or(0);
    let y1 = pts.iter().map(|p| p[1]).max().unwrap_or(0);
    let (w, h) = ((x1 - x0).max(1), (y1 - y0).max(1));
    let rel = |p: [i64; 2]| [p[0] - x0, p[1] - y0];
    let mut block = Drawing {
        size: [w, h],
        ..Drawing::default()
    };
    let mut logos = Vec::new();
    for g in raw {
        match g {
            Raw::Line(p, weight) => block.lines.push(Line {
                points: p.into_iter().map(rel).collect(),
                weight,
            }),
            Raw::Fill(p, c) => block.shapes.push(Shape {
                points: p.into_iter().map(rel).collect(),
                fill: Some(c),
                stroke: None,
                width: 0,
            }),
            Raw::Text {
                at,
                corner,
                text,
                size,
                semibold,
                align,
            } => {
                let a = rel(at);
                let rect = match corner {
                    Some(c) => {
                        let c = rel(c);
                        [
                            a[0].min(c[0]),
                            a[1].min(c[1]),
                            a[0].max(c[0]).max(a[0].min(c[0]) + 1),
                            a[1].max(c[1]).max(a[1].min(c[1]) + 1),
                        ]
                    }
                    // A label: from its anchor to the block's edge on the
                    // side it reads, as tall as its text.
                    None => {
                        let top = (a[1] + size).min(h).max(a[1] + 1);
                        match align {
                            Align::Left => [a[0], a[1], w.max(a[0] + 1), top],
                            Align::Right => [0, a[1], a[0].max(1), top],
                            Align::Centre => {
                                let half = a[0].min(w - a[0]).max(1);
                                [a[0] - half, a[1], a[0] + half, top]
                            }
                        }
                    }
                };
                block.cells.push(Cell {
                    rect,
                    label: String::new(),
                    text,
                    size,
                    weight: if semibold {
                        TextWeight::Semibold
                    } else {
                        TextWeight::Regular
                    },
                    align,
                    fit: Fit::Clip,
                    baseline: Some(0),
                    left_rule: false,
                });
            }
            Raw::Image(r, png) => {
                let file = format!("{id}-logo-{}.png", logos.len() + 1);
                let a = rel([r[0], r[1]]);
                let b = rel([r[2], r[3]]);
                block.images.push(Image {
                    rect: [a[0], a[1], b[0].max(a[0] + 1), b[1].max(a[1] + 1)],
                    file: file.clone(),
                });
                logos.push((file, png));
            }
        }
    }
    // An anchored label sits a quarter of its size off its cell's foot:
    // padding the cells keeps PAD off (the label is placed where Altium
    // drew it, text reading from its anchor).
    for c in &mut block.cells {
        if c.baseline == Some(0) {
            c.baseline = None;
            c.rect[1] = (c.rect[1] - 1_625_000).max(0);
            c.rect[0] = (c.rect[0] - 1_000_000).max(0);
        }
    }
    Ok(Read {
        block,
        logos,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altium_text_reads_as_a_template() {
        assert_eq!(
            text_of("SHEET =SheetNumber OF =SheetTotal"),
            "SHEET {sheet} OF {sheets}"
        );
        assert_eq!(text_of("{x}"), "{{x}}");
        assert_eq!(text_of("=DocumentNumber"), "{number}");
        assert_eq!(text_of("=Drawn By"), "{drawn} By");
        assert_eq!(property("Drawn By"), "drawn_by");
        assert!(crate::props::Template::parse(&text_of("A {b} =Title")).is_ok());
    }

    #[test]
    fn a_bmp_becomes_a_png() {
        // 2 × 1, 24-bit, bottom up: blue then red, rows padded to 8.
        let mut b = Vec::new();
        b.extend(b"BM");
        b.extend(&(54u32 + 8).to_le_bytes());
        b.extend(&[0u8; 4]);
        b.extend(&54u32.to_le_bytes());
        b.extend(&40u32.to_le_bytes());
        b.extend(&2i32.to_le_bytes());
        b.extend(&1i32.to_le_bytes());
        b.extend(&1u16.to_le_bytes());
        b.extend(&24u16.to_le_bytes());
        b.extend(&0u32.to_le_bytes());
        b.extend(&[0u8; 20]);
        b.extend(&[255, 0, 0, 0, 0, 255, 0, 0]);
        let png = bmp_to_png(&b).expect("a PNG");
        let px = resvg::tiny_skia::Pixmap::decode_png(&png).unwrap();
        assert_eq!((px.width(), px.height()), (2, 1));
        let p0 = px.pixel(0, 0).unwrap();
        let p1 = px.pixel(1, 0).unwrap();
        assert_eq!((p0.red(), p0.blue()), (0, 255));
        assert_eq!((p1.red(), p1.blue()), (255, 0));
    }

    #[test]
    fn a_schdot_reads_into_a_block() {
        use crate::altium::schlib::text_record;
        let mut png = resvg::tiny_skia::Pixmap::new(2, 2).unwrap();
        png.fill(resvg::tiny_skia::Color::from_rgba8(0, 0, 255, 255));
        let png = png.encode_png().unwrap();
        let mut b = ryu_cfb::testing::Builder::default();
        let recs = [
            "|RECORD=31|FontIdCount=2|Size1=10|Size2=16|Bold2=T",
            // A 500 × 120 (10 mil) box with a rule and labels.
            "|RECORD=14|Location.X=1000|Location.Y=0|Corner.X=1500|Corner.Y=120",
            "|RECORD=13|Location.X=1000|Location.Y=80|Corner.X=1500|Corner.Y=80|LineWidth=2",
            "|RECORD=4|Location.X=1010|Location.Y=100|Text=TITLE|FontID=1",
            "|RECORD=4|Location.X=1010|Location.Y=85|Text==Title|FontID=2",
            "|RECORD=4|Location.X=1010|Location.Y=10|Text=SHEET =SheetNumber OF =SheetTotal|FontID=1",
            "|RECORD=30|Location.X=1400|Location.Y=10|Corner.X=1490|Corner.Y=70|EmbedImage=T|FileName=C:\\logos\\acme.png",
            "|RECORD=30|Location.X=1300|Location.Y=10|Corner.X=1390|Corner.Y=70|EmbedImage=T|FileName=x.jpg",
        ];
        let mut data = text_record(
            format!(
                "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|Weight={}",
                recs.len()
            )
            .as_bytes(),
        );
        for r in recs {
            data.extend(text_record(r.as_bytes()));
        }
        b.stream("FileHeader", &data);
        let mut store = text_record(b"|HEADER=Icon storage|Weight=2");
        for (name, bytes) in [
            ("C:\\logos\\acme.png", &png[..]),
            ("x.jpg", &[0xFF, 0xD8, 0xFF][..]),
        ] {
            let packed = miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6);
            let mut body = vec![0xD0, name.len() as u8];
            body.extend(name.as_bytes());
            body.extend(&(packed.len() as u32).to_le_bytes());
            body.extend(&packed);
            let mut rec = ((body.len() as u32) | (1 << 24)).to_le_bytes().to_vec();
            rec.extend(body);
            store.extend(rec);
        }
        b.stream("Storage", &store);
        let r = read(&b.build(), "acme_a3", "ACME.SchDot").unwrap();
        // 500 × 120 of 10 mil: 127 × 30.48 mm.
        assert_eq!(r.block.size, [127_000_000, 30_480_000]);
        let texts: Vec<&str> = r.block.cells.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["TITLE", "{title}", "SHEET {page} OF {pages}"]);
        assert_eq!(r.block.cells[1].weight, TextWeight::Semibold);
        assert_eq!(r.block.lines.len(), 2);
        assert_eq!(r.logos.len(), 1);
        assert_eq!(r.logos[0].0, "acme_a3-logo-1.png");
        assert_eq!(r.block.images[0].file, "acme_a3-logo-1.png");
        assert!(
            r.notes
                .iter()
                .any(|n| n.0.error.code == Code::TitleBlockImageUnsupported)
        );
        let t = crate::title_block::Template {
            name: "Acme".into(),
            variants: BTreeMap::from([(crate::title_block::Variant::First, r.block)]),
        };
        assert!(t.check().is_empty(), "{:?}", t.check());
    }
}
