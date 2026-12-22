//! Sketch text (design 1529, plan 55.B): fonts resolved, texts laid out at
//! their anchors, their glyphs as keyed curves, united.

use crate::doc::project::ImportFile;
use crate::doc::sketch::FontRef;
use crate::error::{Code, Error, Result};
use ryu_draw::font::outline::{Bundled, Font};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A text's face: a bundled one, or a project file's bytes as read.
#[derive(Clone, Debug, PartialEq)]
pub enum Face {
    Bundled(Bundled),
    File {
        path: String,
        bytes: Arc<[u8]>,
        blake3: String,
    },
}

impl Face {
    /// What names the exact face: its bundled ID, or its file's BLAKE3.
    pub fn id(&self) -> &str {
        match self {
            Face::Bundled(b) => b.id(),
            Face::File { blake3, .. } => blake3,
        }
    }

    /// The font as the file names it: the bundled ID, or the path.
    pub fn named(&self) -> &str {
        match self {
            Face::Bundled(b) => b.id(),
            Face::File { path, .. } => path,
        }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Face::Bundled(b) => b.bytes(),
            Face::File { bytes, .. } => bytes,
        }
    }
}

/// The bundled IDs, for `font_missing`'s list.
fn bundled_ids() -> Vec<&'static str> {
    Bundled::ALL.iter().map(|b| b.id()).collect()
}

/// `font_missing` for `font`: a bundled name ryucad doesn't know, or a
/// project file that isn't there.
pub fn font_missing(font: &str) -> Error {
    Error::new(
        Code::FontMissing,
        format!(
            "no font {font}: bundled fonts are {}; for any other, copy its file into the project's fonts/ folder and name its path",
            bundled_ids().join(", ")
        ),
    )
    .with("font", font)
    .with("bundled", bundled_ids())
    .with(
        "hint",
        "copy the font file into fonts/ (fonts/<name>.ttf or .otf), commit it, and name its path",
    )
}

/// The face `font` names: a bundled one by ID or by name, any case, or a
/// project file under `fonts/` whose hash is the one recorded.
pub fn resolve(font: &FontRef, fonts: &BTreeMap<String, ImportFile>) -> Result<Face> {
    match font {
        FontRef::Bundled(name) => Bundled::from_name(name)
            .map(Face::Bundled)
            .ok_or_else(|| font_missing(name)),
        FontRef::File { path, blake3 } => {
            let found = fonts.get(path).ok_or_else(|| font_missing(path))?;
            if found.blake3 != *blake3 {
                return Err(Error::new(
                    Code::FontMismatch,
                    format!("{path} has changed since its hash was recorded"),
                )
                .with("font", path)
                .with("recorded", blake3)
                .with("found", &found.blake3)
                .with(
                    "hint",
                    "set the text's font to the same path (sketch edit set font) to record the file as it is, or run `ryucad doctor --repair`",
                ));
            }
            Ok(Face::File {
                path: path.clone(),
                bytes: found.bytes.clone(),
                blake3: found.blake3.clone(),
            })
        }
    }
}

/// The face's font, read: a collection, CFF2, a face with no outlines or
/// no cap height, or bytes that aren't a font are `font_unsupported`.
pub fn font_of(face: &Face) -> Result<Font<'_>> {
    Font::from_bytes(face.bytes()).map_err(|e| {
        Error::new(
            Code::FontUnsupported,
            format!("{} can't be used: {}", face.named(), e.reason()),
        )
        .with("font", face.named())
        .with("reason", e.reason())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::project::ImportFile;
    use crate::doc::sketch::FontRef;
    use crate::error::Code;
    use std::collections::BTreeMap;

    fn inter_bytes() -> Vec<u8> {
        ryu_draw::font::outline::Bundled::InterRegular
            .bytes()
            .to_vec()
    }

    #[test]
    fn bundled_fonts_resolve_by_id_or_name() {
        let none = BTreeMap::new();
        for name in ["inter-4.1-regular", "Inter", "inter regular", "INTER"] {
            let f = resolve(&FontRef::Bundled(name.into()), &none).unwrap();
            assert_eq!(f.id(), "inter-4.1-regular", "{name}");
            assert!(font_of(&f).is_ok());
        }
        let f = resolve(&FontRef::Bundled("Inter SemiBold".into()), &none).unwrap();
        assert_eq!(f.id(), "inter-4.1-semibold");
        let e = resolve(&FontRef::Bundled("Arial Black".into()), &none).unwrap_err();
        assert_eq!(e.code, Code::FontMissing);
        assert_eq!(e.details["font"], "Arial Black");
        assert_eq!(
            e.details["bundled"],
            serde_json::json!(["inter-4.1-regular", "inter-4.1-semibold"])
        );
        assert!(e.details["hint"].as_str().unwrap().contains("fonts/"));
    }

    #[test]
    fn project_fonts_resolve_by_path_and_hash() {
        let file = ImportFile::new(inter_bytes());
        let fonts: BTreeMap<String, ImportFile> =
            [("fonts/inter.ttf".to_owned(), file.clone())].into();
        let r = |path: &str, blake3: &str| {
            resolve(
                &FontRef::File {
                    path: path.into(),
                    blake3: blake3.into(),
                },
                &fonts,
            )
        };
        let f = r("fonts/inter.ttf", &file.blake3).unwrap();
        assert_eq!(f.id(), file.blake3);
        assert!(font_of(&f).is_ok());
        let e = r("fonts/other.ttf", &file.blake3).unwrap_err();
        assert_eq!(e.code, Code::FontMissing);
        assert_eq!(e.details["font"], "fonts/other.ttf");
        let stale = "0".repeat(64);
        let e = r("fonts/inter.ttf", &stale).unwrap_err();
        assert_eq!(e.code, Code::FontMismatch);
        assert_eq!(e.details["recorded"], stale);
        assert_eq!(e.details["found"], file.blake3);
        assert!(e.details["hint"].as_str().unwrap().contains("doctor"));
    }

    #[test]
    fn a_file_that_isnt_a_font_is_unsupported() {
        let file = ImportFile::new(b"not a font".to_vec());
        let fonts: BTreeMap<String, ImportFile> =
            [("fonts/junk.ttf".to_owned(), file.clone())].into();
        let f = resolve(
            &FontRef::File {
                path: "fonts/junk.ttf".into(),
                blake3: file.blake3.clone(),
            },
            &fonts,
        )
        .unwrap();
        let e = font_of(&f).err().unwrap();
        assert_eq!(e.code, Code::FontUnsupported);
        assert_eq!(e.details["font"], "fonts/junk.ttf");
        assert_eq!(e.details["reason"], "unreadable");
    }
}
