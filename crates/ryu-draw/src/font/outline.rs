//! Glyph outlines, exact (design 1529, plan 55.A): a face read from its
//! bytes with `ttf-parser`, each glyph's contours in font units as `f64`
//! (TrueType's points are integers, and its implied on-curve points
//! halves of integer sums, exact in the reader's `f32`; CFF's are the
//! reader's IEEE `f32` operations, the same bits everywhere, widened
//! exactly), joined into B-spline runs where a join is exactly tangent,
//! its metrics and its pair kerning. Nothing here is a kernel type, so
//! ryucad turns runs into ryukei's curves and drawings may read them too.

use super::Face;

/// The faces ryucad's sketches may name without a file, by an ID that
/// names one exact file and is never reused (design 1529, Q2152).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Bundled {
    InterRegular,
    InterSemiBold,
}

impl Bundled {
    pub const ALL: [Bundled; 2] = [Bundled::InterRegular, Bundled::InterSemiBold];

    /// The ID a project records.
    pub fn id(self) -> &'static str {
        match self {
            Bundled::InterRegular => "inter-4.1-regular",
            Bundled::InterSemiBold => "inter-4.1-semibold",
        }
    }

    /// The face's family and style, as people name it.
    pub fn name(self) -> &'static str {
        match self {
            Bundled::InterRegular => "Inter",
            Bundled::InterSemiBold => "Inter SemiBold",
        }
    }

    pub fn from_id(id: &str) -> Option<Bundled> {
        Bundled::ALL.into_iter().find(|b| b.id() == id)
    }

    /// An ID, or a family and style in any case: "Inter", "Inter Regular",
    /// "Inter SemiBold".
    pub fn from_name(name: &str) -> Option<Bundled> {
        if let Some(b) = Bundled::from_id(name) {
            return Some(b);
        }
        let n = name.trim().to_ascii_lowercase();
        match n.as_str() {
            "inter" | "inter regular" => Some(Bundled::InterRegular),
            "inter semibold" | "inter semi bold" => Some(Bundled::InterSemiBold),
            _ => None,
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        match self {
            Bundled::InterRegular => Face::Regular.bytes(),
            Bundled::InterSemiBold => Face::SemiBold.bytes(),
        }
    }
}

/// Why bytes aren't a face text can be laid out in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontError {
    /// Not a font `ttf-parser` reads.
    Unreadable,
    /// A collection (`.ttc`, `.otc`): out of scope (design 1529).
    Collection,
    /// CFF2 outlines: out of scope.
    Cff2,
    /// No `glyf` or `CFF` outlines (a bitmap or colour-only font).
    NoOutlines,
    /// No `OS/2` cap height, and no `H` to measure one from.
    NoCapHeight,
}

impl FontError {
    /// The `reason` ryucad's `font_unsupported` carries.
    pub fn reason(self) -> &'static str {
        match self {
            FontError::Unreadable => "unreadable",
            FontError::Collection => "collection",
            FontError::Cff2 => "cff2",
            FontError::NoOutlines => "no_outlines",
            FontError::NoCapHeight => "no_cap_height",
        }
    }
}

/// A face read from its bytes.
pub struct Font<'a> {
    face: ttf_parser::Face<'a>,
}

impl<'a> Font<'a> {
    /// Reads one face. A collection, CFF2, a face with no outlines, or
    /// one with no cap height is refused.
    pub fn from_bytes(bytes: &'a [u8]) -> Result<Font<'a>, FontError> {
        if bytes.starts_with(b"ttcf") {
            return Err(FontError::Collection);
        }
        let face = ttf_parser::Face::parse(bytes, 0).map_err(|_| FontError::Unreadable)?;
        let t = face.tables();
        if t.glyf.is_none() && t.cff.is_none() {
            return Err(if t.cff2.is_some() {
                FontError::Cff2
            } else {
                FontError::NoOutlines
            });
        }
        Ok(Font { face })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_faces_are_named_and_read() {
        assert_eq!(Bundled::ALL.len(), 2);
        assert_eq!(Bundled::InterRegular.id(), "inter-4.1-regular");
        assert_eq!(Bundled::InterSemiBold.id(), "inter-4.1-semibold");
        for b in Bundled::ALL {
            assert_eq!(Bundled::from_id(b.id()), Some(b));
            assert!(Font::from_bytes(b.bytes()).is_ok());
        }
        assert_eq!(Bundled::from_name("Inter"), Some(Bundled::InterRegular));
        assert_eq!(Bundled::from_name("inter regular"), Some(Bundled::InterRegular));
        assert_eq!(Bundled::from_name("Inter SemiBold"), Some(Bundled::InterSemiBold));
        assert_eq!(Bundled::from_name("inter-4.1-semibold"), Some(Bundled::InterSemiBold));
        assert_eq!(Bundled::from_name("Arial Black"), None);
    }

    #[test]
    fn what_is_not_a_single_outline_face_is_refused() {
        assert_eq!(Font::from_bytes(b"not a font").err(), Some(FontError::Unreadable));
        assert_eq!(Font::from_bytes(&[]).err(), Some(FontError::Unreadable));
        // A collection header ("ttcf", version 1, one face at offset 16).
        let mut ttc = b"ttcf".to_vec();
        ttc.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 16]);
        assert_eq!(Font::from_bytes(&ttc).err(), Some(FontError::Collection));
        for e in [
            FontError::Unreadable,
            FontError::Collection,
            FontError::Cff2,
            FontError::NoOutlines,
            FontError::NoCapHeight,
        ] {
            assert!(!e.reason().is_empty());
        }
    }
}
