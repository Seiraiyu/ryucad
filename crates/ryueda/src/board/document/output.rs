//! A built board document written (design 1357): each sheet as SVG (sheet
//! millimetres, white paper), PNG (resvg, Inter alone), DXF (millimetres
//! or inches), and the document as one PDF, a page and a bookmark a
//! sheet. No time stamps: the same document gives the same bytes.

use super::DocUnit;
use super::build::{Built, SheetBuilt};
use crate::error::{Code, Error, Result};
use ryu_draw::Colour;

pub fn svg(s: &SheetBuilt) -> String {
    ryu_draw::svg::write(s.paper, &s.items, Some(Colour::WHITE))
}

/// A sheet as PNG at `px_per_mm` (0.5 to 40).
pub fn png(s: &SheetBuilt, px_per_mm: f32) -> Result<Vec<u8>> {
    if !(0.5..=40.0).contains(&px_per_mm) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("a scale is 0.5 to 40 pixels a millimetre, not {px_per_mm}"),
        )
        .with("param", "scale"));
    }
    crate::schemcmd::png(&svg(s), px_per_mm)
}

pub fn dxf(s: &SheetBuilt, unit: DocUnit) -> Result<Vec<u8>> {
    let u = match unit {
        DocUnit::Mm => ryu_draw::dxf::Unit::Mm,
        DocUnit::In => ryu_draw::dxf::Unit::In,
    };
    ryu_draw::dxf::write(s.paper, &s.items, u)
        .map_err(|e| Error::new(Code::Internal, format!("the DXF couldn't be written: {e}")))
}

/// Every sheet as one PDF titled `title`.
pub fn pdf(b: &Built, title: &str) -> Vec<u8> {
    let all: Vec<ryu_draw::Item> = b
        .sheets
        .iter()
        .flat_map(|s| s.items.iter().cloned())
        .collect();
    let doc = ryu_draw::pdf::Doc {
        title,
        creator: "ryueda",
        pt: ryu_draw::pdf::PT_PER_MM,
        chars: ryu_draw::pdf::chars(&all),
    };
    let pages: Vec<ryu_draw::pdf::Page> = b
        .sheets
        .iter()
        .map(|s| ryu_draw::pdf::Page {
            size: s.paper,
            links: Vec::new(),
        })
        .collect();
    let marks: Vec<ryu_draw::pdf::Mark> = b
        .sheets
        .iter()
        .enumerate()
        .map(|(i, s)| ryu_draw::pdf::Mark {
            title: format!("Sheet {}", s.key),
            page: i,
            children: Vec::new(),
        })
        .collect();
    ryu_draw::pdf::write(&doc, &pages, &marks, &mut |i, c| {
        c.items(&b.sheets[i].items)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::document::build::{
        build,
        tests::{PLACED, doc, inputs},
    };

    #[test]
    fn each_format_writes_the_same_bytes_twice() {
        let b = build(&doc(PLACED), &inputs());
        let s = &b.sheets[0];
        let svg1 = svg(s);
        assert!(svg1.starts_with("<svg") || svg1.starts_with("<?xml"));
        assert_eq!(svg(s), svg1);
        let pdf1 = pdf(&b, "Fab");
        assert!(pdf1.starts_with(b"%PDF-"));
        assert_eq!(pdf(&b, "Fab"), pdf1);
        let dxf1 = dxf(s, crate::board::document::DocUnit::Mm).unwrap();
        assert_eq!(dxf(s, crate::board::document::DocUnit::Mm).unwrap(), dxf1);
        let png1 = png(s, 2.0).unwrap();
        assert_eq!(&png1[1..4], b"PNG");
        assert!(png(s, 100.0).is_err());
    }
}
