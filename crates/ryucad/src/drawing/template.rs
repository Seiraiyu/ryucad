//! The templates ryucad compiles in (design 417): `asme-a` to `asme-e`,
//! ASME Y14.1 borders, zones and title block, and `iso-a4` to `iso-a0`,
//! ISO 5457 borders and zones with an ISO 7200 title block. Each is made
//! for the sheet it is used on, in either orientation, from its paper
//! alone: no file, so a drawing builds with nothing but `ryucad`. The
//! border, margins and zones are `ryu_draw::frame`'s (design 1357); the
//! title blocks are ryucad's.

use crate::doc::drawing::{Orientation, Size};
use crate::doc::drawing_template::{Anchor, Part, Template, Text, builtin, parse_fields};
use crate::error::{Code, Error, Result};
use ryu_draw::frame::{self, Rows};

/// The template `id` for a sheet of `size` turned `orientation`: a
/// built-in one made for it, else the project's file (`project`). A
/// project template drawn for another size or orientation is used as it
/// is (its geometry is the project's to keep right).
pub fn resolve(
    id: &str,
    size: Size,
    orientation: Orientation,
    project: Option<&Result<Template>>,
) -> Result<Template> {
    if builtin(id) {
        return Ok(compiled(id, size, orientation));
    }
    match project {
        Some(Ok(t)) => Ok(t.clone()),
        Some(Err(e)) => Err(e.clone()),
        None => Err(Error::new(
            Code::TemplateNotFound,
            format!("template {id} is neither built in nor in templates/"),
        )
        .with("template", id)),
    }
}

/// A frame's text as a template's: its fields parsed (a frame's texts
/// are ryucad's own, so they always parse).
fn text(t: ryu_draw::frame::Text) -> Text {
    let pieces = parse_fields(&t.text).unwrap_or_else(|_| vec![Part::Literal(t.text.clone())]);
    Text {
        at: t.at,
        size: t.size,
        anchor: match t.anchor {
            ryu_draw::Anchor::Start => Anchor::Start,
            ryu_draw::Anchor::Middle => Anchor::Middle,
            ryu_draw::Anchor::End => Anchor::End,
        },
        text: t.text,
        pieces,
    }
}

/// ISO 7200's title block: 180 mm wide, its fields in rows of cells.
const ISO_BLOCK: Rows = &[
    (
        9.0,
        &[
            (40.0, "Created by", "{drawn_by}"),
            (40.0, "Approved by", "{approved_by}"),
            (40.0, "Date of issue", "{date}"),
            (30.0, "Scale", "{scale}"),
            (30.0, "Sheet", "{sheet}/{sheets}"),
        ],
    ),
    (
        9.0,
        &[
            (40.0, "Material", "{material}"),
            (40.0, "Standard", "{standard}"),
            (60.0, "Document number", "{number}"),
            (40.0, "Revision", "{revision}"),
        ],
    ),
    (
        14.0,
        &[(120.0, "Title", "{name}"), (60.0, "Owner", "{owner}")],
    ),
];

/// ASME Y14.1's title block: 178 mm (7 in) wide on every size here.
const ASME_BLOCK: Rows = &[
    (
        8.0,
        &[
            (50.0, "SCALE", "{scale}"),
            (50.0, "STANDARD", "{standard}"),
            (77.8, "SHEET", "{sheet} OF {sheets}"),
        ],
    ),
    (
        10.0,
        &[
            (20.0, "SIZE", "{size}"),
            (117.8, "DWG NO", "{number}"),
            (40.0, "REV", "{revision}"),
        ],
    ),
    (
        10.0,
        &[
            (60.0, "DRAWN", "{drawn_by}"),
            (40.0, "DATE", "{date}"),
            (77.8, "MATERIAL", "{material}"),
        ],
    ),
    (14.0, &[(177.8, "TITLE", "{name}")]),
];

/// The built-in template `id` (one of [`builtin`]'s) made for a sheet of
/// `size` turned `orientation`: `ryu_draw`'s frame in the template's
/// standard, with its title block in the frame's lower right corner.
pub fn compiled(id: &str, size: Size, orientation: Orientation) -> Template {
    let iso = id.starts_with("iso-");
    let standard = if iso {
        ryu_draw::Standard::Iso
    } else {
        ryu_draw::Standard::Asme
    };
    let mut f = frame::sheet(size, orientation, standard);
    let corner = [f.area[1][0], f.area[0][1]];
    let keep = if iso {
        frame::block(&mut f, corner, 180.0, ISO_BLOCK)
    } else {
        frame::block(&mut f, corner, 177.8, ASME_BLOCK)
    };
    f.keep_out.push(keep);
    Template {
        size: f.size,
        orientation: f.orientation,
        area: f.area,
        keep_out: f.keep_out,
        lines: f.lines,
        thin: f.thin,
        texts: f.texts.into_iter().map(text).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::drawing_template::BUILTIN;

    #[test]
    fn every_built_in_template_fits_its_paper_and_reads_back() {
        for id in BUILTIN {
            for o in [Orientation::Landscape, Orientation::Portrait] {
                let size = match id.strip_prefix("iso-") {
                    Some(n) => Size::parse(&format!("iso_{n}")).unwrap(),
                    None => Size::parse(&format!("ansi_{}", &id[5..])).unwrap(),
                };
                let t = compiled(id, size, o);
                let paper = size.paper(o);
                let inside = |p: [f64; 2]| {
                    p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= paper[0] && p[1] <= paper[1]
                };
                for l in t.lines.iter().chain(&t.thin) {
                    assert!(l.iter().all(|p| inside(*p)), "{id} {o:?}");
                }
                for x in &t.texts {
                    assert!(inside(x.at), "{id} {o:?} {:?}", x.text);
                }
                // The title block lies in the area, in its lower right.
                let [lo, hi] = t.area;
                let k = t.keep_out[0];
                assert!(k[0][0] >= lo[0] && k[1][0] <= hi[0] + 1e-9 && k[0][1] >= lo[1] - 1e-9);
                assert!((k[1][0] - hi[0]).abs() < 1e-9 && (k[0][1] - lo[1]).abs() < 1e-9);
                // It is a template a project could write.
                let again = Template::from_json(&t.to_json()).unwrap();
                assert_eq!(again.lines, t.lines, "{id}");
                assert_eq!(again.texts.len(), t.texts.len());
            }
        }
    }

    #[test]
    fn a_template_neither_built_in_nor_in_the_project_is_not_found() {
        let e = resolve("ours", Size::AnsiB, Orientation::Landscape, None).unwrap_err();
        assert_eq!(e.code, Code::TemplateNotFound);
        let t = resolve("asme-b", Size::AnsiB, Orientation::Landscape, None).unwrap();
        assert!(t.texts.iter().any(|x| x.text == "{number}"));
        let iso = resolve("iso-a3", Size::IsoA3, Orientation::Landscape, None).unwrap();
        assert!(iso.texts.iter().any(|x| x.text == "Document number"));
        assert!((iso.area[0][0] - 20.0).abs() < 1e-12);
    }
}
