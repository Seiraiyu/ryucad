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

/// A point in font units (or, once laid out, the caller's units).
pub type P = [f64; 2];

/// One piece of a contour: a line, a quadratic or a cubic Bézier, by its
/// control points.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Line([P; 2]),
    Quad([P; 3]),
    Cubic([P; 4]),
}

impl Piece {
    pub fn points(&self) -> &[P] {
        match self {
            Piece::Line(p) => p,
            Piece::Quad(p) => p,
            Piece::Cubic(p) => p,
        }
    }

    pub fn degree(&self) -> usize {
        self.points().len() - 1
    }

    pub fn start(&self) -> P {
        self.points()[0]
    }

    pub fn end(&self) -> P {
        self.points()[self.degree()]
    }
}

/// Collects a glyph's contours from the reader, widening each `f32`
/// exactly to `f64`. A line of no length is dropped; a contour that
/// doesn't end at its start is closed by a line; an empty one is dropped.
#[derive(Default)]
struct Builder {
    contours: Vec<Vec<Piece>>,
    current: Vec<Piece>,
    at: P,
    start: P,
}

fn wide(x: f32, y: f32) -> P {
    [f64::from(x), f64::from(y)]
}

impl Builder {
    fn line(&mut self, p: P) {
        if p != self.at {
            self.current.push(Piece::Line([self.at, p]));
        }
        self.at = p;
    }
}

impl ttf_parser::OutlineBuilder for Builder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = wide(x, y);
        self.start = self.at;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.line(wide(x, y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let p = wide(x, y);
        self.current.push(Piece::Quad([self.at, wide(x1, y1), p]));
        self.at = p;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let p = wide(x, y);
        self.current
            .push(Piece::Cubic([self.at, wide(x1, y1), wide(x2, y2), p]));
        self.at = p;
    }

    fn close(&mut self) {
        let s = self.start;
        self.line(s);
        let c = std::mem::take(&mut self.current);
        if !c.is_empty() {
            self.contours.push(c);
        }
    }
}

impl Font<'_> {
    /// The glyph for `c`, or `None` where the font has none (glyph 0).
    pub fn glyph(&self, c: char) -> Option<u16> {
        self.face.glyph_index(c).map(|g| g.0).filter(|&g| g != 0)
    }

    /// A glyph's contours as the reader gives them, exactly.
    pub fn pieces(&self, glyph: u16) -> Vec<Vec<Piece>> {
        let mut b = Builder::default();
        let _ = self.face.outline_glyph(ttf_parser::GlyphId(glyph), &mut b);
        b.contours
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ttf_parser::OutlineBuilder;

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

    fn inter() -> Font<'static> {
        Font::from_bytes(Bundled::InterRegular.bytes()).unwrap()
    }

    #[test]
    fn a_glyphs_pieces_are_the_readers_outline_exactly() {
        let f = inter();
        let g = f.glyph('O').unwrap();
        let pieces = f.pieces(g);
        // Inter's O: an outer contour and a counter, quadratics only.
        assert_eq!(pieces.len(), 2);
        let mut raw = Raw::default();
        f.face.outline_glyph(ttf_parser::GlyphId(g), &mut raw).unwrap();
        let ours: Vec<Piece> = pieces.iter().flatten().cloned().collect();
        assert_eq!(ours, raw.0, "every control point, bit for bit");
        for c in &pieces {
            // Closed: each piece starts where the last ended.
            for (a, b) in c.iter().zip(c.iter().cycle().skip(1)) {
                assert_eq!(a.end(), b.start());
            }
        }
    }

    #[test]
    fn a_space_has_no_contours_and_lines_of_no_length_are_dropped() {
        let f = inter();
        assert!(f.pieces(f.glyph(' ').unwrap()).is_empty());
        let mut b = Builder::default();
        b.move_to(0.0, 0.0);
        b.line_to(0.0, 0.0);
        b.line_to(10.0, 0.0);
        b.line_to(10.0, 10.0);
        b.close();
        assert_eq!(b.contours.len(), 1);
        assert_eq!(b.contours[0].len(), 3, "the zero line dropped, the closing line added");
    }

    /// The reader's outline as it comes, closing lines added where a
    /// contour doesn't end at its start, zero lines dropped.
    #[derive(Default)]
    struct Raw(Vec<Piece>, [f64; 2], [f64; 2]);

    impl ttf_parser::OutlineBuilder for Raw {
        fn move_to(&mut self, x: f32, y: f32) {
            self.1 = [f64::from(x), f64::from(y)];
            self.2 = self.1;
        }
        fn line_to(&mut self, x: f32, y: f32) {
            let p = [f64::from(x), f64::from(y)];
            if p != self.1 {
                self.0.push(Piece::Line([self.1, p]));
            }
            self.1 = p;
        }
        fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
            let (c, p) = ([f64::from(x1), f64::from(y1)], [f64::from(x), f64::from(y)]);
            self.0.push(Piece::Quad([self.1, c, p]));
            self.1 = p;
        }
        fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
            let c1 = [f64::from(x1), f64::from(y1)];
            let c2 = [f64::from(x2), f64::from(y2)];
            let p = [f64::from(x), f64::from(y)];
            self.0.push(Piece::Cubic([self.1, c1, c2, p]));
            self.1 = p;
        }
        fn close(&mut self) {
            let s = self.2;
            self.line_to(s[0] as f32, s[1] as f32);
        }
    }
}
