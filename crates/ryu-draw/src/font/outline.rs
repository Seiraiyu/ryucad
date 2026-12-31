//! Glyph outlines, exact (design 1529, plan 55.A): a face read from its
//! bytes with `ttf-parser`, each glyph's contours in font units as `f64`
//! (TrueType's points are integers, and its implied on-curve points
//! halves of integer sums, exact in the reader's `f32`; CFF's are the
//! reader's IEEE `f32` operations, the same bits everywhere, widened
//! exactly), joined into B-spline runs where a join is exactly tangent,
//! its metrics and its pair kerning. Nothing here is a kernel type, so
//! ryucad turns runs into ryukei's curves and drawings may read them too.

use super::Face;
use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
use ttf_parser::{GlyphId, Tag};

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
    cap: f64,
    kern_lookups: Vec<u16>,
    /// How many of the `cmap`'s subtables may be read ([`sound_cmaps`]).
    cmaps: u16,
}

/// How many of the face's `cmap` subtables, from the first, hold as many
/// records as they say. `ttf-parser` reads none from the first that
/// doesn't, but where the count is past 4 GiB of records it asserts so, in
/// a debug build, before it looks (#2107).
fn sound_cmaps(face: &ttf_parser::Face<'_>) -> u16 {
    let Some(cmap) = face.raw_face().table(Tag::from_bytes(b"cmap")) else {
        return 0;
    };
    let long = |at: usize| -> Option<usize> {
        let b = cmap.get(at..at.checked_add(4)?)?;
        Some(u32::from_be_bytes(b.try_into().ok()?) as usize)
    };
    let short = |at: usize| -> Option<u16> {
        let b = cmap.get(at..at.checked_add(2)?)?;
        Some(u16::from_be_bytes(b.try_into().ok()?))
    };
    let sound = |i: u16| -> Option<bool> {
        let at = long(8 + 8 * usize::from(i))?;
        // The formats counted in 32 bits: where the count is, and what
        // one record takes.
        let (count, size) = match short(at)? {
            10 => (16, 2),
            12 | 13 => (12, 12),
            14 => (6, 11),
            _ => return Some(true),
        };
        let records = at.checked_add(count + 4)?;
        let bytes = long(at.checked_add(count)?)?.checked_mul(size)?;
        Some(records.checked_add(bytes)? <= cmap.len())
    };
    let n = short(2).unwrap_or(0);
    (0..n).find(|&i| sound(i) != Some(true)).unwrap_or(n)
}

/// The glyph a face's first `cmaps` subtables have for `c`, as
/// `ttf_parser::Face::glyph_index` finds it over them all.
fn glyph_in(face: &ttf_parser::Face<'_>, cmaps: u16, c: char) -> Option<GlyphId> {
    let subtables = face.tables().cmap?.subtables;
    (0..cmaps)
        .map_while(|i| subtables.get(i))
        .filter(|s| s.is_unicode())
        .find_map(|s| s.glyph_index(u32::from(c)))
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
        let cmaps = sound_cmaps(&face);
        let cap = face
            .capital_height()
            .filter(|&c| c > 0)
            .map(f64::from)
            .or_else(|| {
                let h = glyph_in(&face, cmaps, 'H')?;
                let b = face.glyph_bounding_box(h)?;
                (b.y_max > 0).then_some(f64::from(b.y_max))
            })
            .ok_or(FontError::NoCapHeight)?;
        let kern_lookups = kern_lookups(&face);
        Ok(Font {
            face,
            cap,
            kern_lookups,
            cmaps,
        })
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
        glyph_in(&self.face, self.cmaps, c)
            .map(|g| g.0)
            .filter(|&g| g != 0)
    }

    /// A glyph's contours as the reader gives them, exactly.
    pub fn pieces(&self, glyph: u16) -> Vec<Vec<Piece>> {
        let mut b = Builder::default();
        let _ = self.face.outline_glyph(ttf_parser::GlyphId(glyph), &mut b);
        b.contours
    }
}

/// A stretch of a contour: a line, or one clamped B-spline of one
/// degree over several Bézier pieces, `knots` its distinct knots and
/// `mults` their multiplicities (as `ryukei::geom::KnotVector::clamped`
/// takes them).
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Line([P; 2]),
    Spline {
        degree: usize,
        points: Vec<P>,
        knots: Vec<f64>,
        mults: Vec<usize>,
    },
}

impl Run {
    /// The Bézier pieces it is made of, in order.
    pub fn pieces(&self) -> Vec<Piece> {
        match self {
            Run::Line(p) => vec![Piece::Line(*p)],
            Run::Spline { degree, points, .. } => (0..(points.len() - 1) / degree)
                .map(|k| {
                    let s = &points[k * degree..=(k + 1) * degree];
                    match degree {
                        2 => Piece::Quad([s[0], s[1], s[2]]),
                        _ => Piece::Cubic([s[0], s[1], s[2], s[3]]),
                    }
                })
                .collect(),
        }
    }

    /// Every point, each run's points mapped by `f` (layout places them).
    pub fn map(&self, f: impl Fn(P) -> P) -> Run {
        match self {
            Run::Line([a, b]) => Run::Line([f(*a), f(*b)]),
            Run::Spline {
                degree,
                points,
                knots,
                mults,
            } => Run::Spline {
                degree: *degree,
                points: points.iter().map(|p| f(*p)).collect(),
                knots: knots.clone(),
                mults: mults.clone(),
            },
        }
    }
}

/// A closed contour as runs, each ending where the next starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Contour {
    pub runs: Vec<Run>,
}

/// Whether the join from `a` into `b` is exactly tangent.
fn tangent_join(a: &Piece, b: &Piece) -> bool {
    let (pa, pb) = (a.points(), b.points());
    let (before, j, after) = (pa[pa.len() - 2], a.end(), pb[1]);
    let u = [j[0] - before[0], j[1] - before[1]];
    let v = [after[0] - j[0], after[1] - j[1]];
    u[0] * v[1] - u[1] * v[0] == 0.0 && u[0] * v[0] + u[1] * v[1] > 0.0
}

/// Whether `b` may continue the run `a` ends: two curves of one degree
/// meeting tangentially.
fn continues(a: &Piece, b: &Piece) -> bool {
    a.degree() > 1 && a.degree() == b.degree() && tangent_join(a, b)
}

fn spline(pieces: &[Piece]) -> Run {
    let degree = pieces[0].degree();
    let mut points = pieces[0].points().to_vec();
    for p in &pieces[1..] {
        points.extend_from_slice(&p.points()[1..]);
    }
    let n = pieces.len();
    let knots = (0..=n).map(|k| k as f64).collect();
    let mut mults = vec![degree; n + 1];
    mults[0] = degree + 1;
    mults[n] = degree + 1;
    Run::Spline {
        degree,
        points,
        knots,
        mults,
    }
}

fn run_of(pieces: &[Piece]) -> Run {
    match &pieces[0] {
        Piece::Line(p) => Run::Line(*p),
        _ => spline(pieces),
    }
}

/// A contour's pieces as runs: rotated to start at its first corner, cut
/// at every corner; one with no corner cut at its start and its middle.
fn runs(pieces: &[Piece]) -> Contour {
    let n = pieces.len();
    let corner = (0..n).find(|&i| !continues(&pieces[(i + n - 1) % n], &pieces[i]));
    let (start, cuts): (usize, Vec<usize>) = match corner {
        Some(s) => {
            let cuts = (1..n)
                .filter(|&k| !continues(&pieces[(s + k - 1) % n], &pieces[(s + k) % n]))
                .collect();
            (s, cuts)
        }
        None => (0, vec![]),
    };
    let rotated: Vec<Piece> = (0..n).map(|k| pieces[(start + k) % n].clone()).collect();
    let mut bounds = vec![0];
    bounds.extend(cuts);
    bounds.push(n);
    // One run round the whole contour would start and end at one point:
    // cut it at its middle piece too.
    if bounds.len() == 2 && n > 1 {
        bounds.insert(1, n / 2);
    }
    Contour {
        runs: bounds
            .windows(2)
            .map(|w| run_of(&rotated[w[0]..w[1]]))
            .collect(),
    }
}

impl Font<'_> {
    /// A glyph's contours as runs (in font units).
    pub fn contours(&self, glyph: u16) -> Vec<Contour> {
        self.pieces(glyph).iter().map(|c| runs(c)).collect()
    }
}

impl Font<'_> {
    pub fn units_per_em(&self) -> f64 {
        f64::from(self.face.units_per_em())
    }

    /// The cap height in font units: `OS/2.sCapHeight`, or `H`'s top.
    pub fn cap_height(&self) -> f64 {
        self.cap
    }

    /// Baseline to baseline in font units: `hhea` ascender − descender +
    /// line gap.
    pub fn line_height(&self) -> f64 {
        f64::from(self.face.ascender()) - f64::from(self.face.descender())
            + f64::from(self.face.line_gap())
    }

    /// A glyph's advance in font units.
    pub fn advance(&self, glyph: u16) -> f64 {
        f64::from(
            self.face
                .glyph_hor_advance(ttf_parser::GlyphId(glyph))
                .unwrap_or(0),
        )
    }
}

/// The GPOS lookups of the `kern` features of one language system,
/// deduplicated, in order: `latn`'s default, else `DFLT`'s, else the first
/// script's. Text isn't split by script, and lookups of features other
/// systems list would add a pair twice where two of them hold it.
fn kern_lookups(face: &ttf_parser::Face<'_>) -> Vec<u16> {
    let Some(gpos) = face.tables().gpos else {
        return Vec::new();
    };
    let script = |t: &[u8; 4]| {
        let t = Tag::from_bytes(t);
        gpos.scripts.into_iter().find(|s| s.tag == t)
    };
    let Some(system) = script(b"latn")
        .or_else(|| script(b"DFLT"))
        .or_else(|| gpos.scripts.into_iter().next())
        .and_then(|s| s.default_language)
    else {
        return Vec::new();
    };
    let kern = Tag::from_bytes(b"kern");
    let mut out: Vec<u16> = system
        .required_feature
        .into_iter()
        .chain(system.feature_indices)
        .filter_map(|i| gpos.features.get(i))
        .filter(|f| f.tag == kern)
        .flat_map(|f| f.lookup_indices.into_iter())
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A pair subtable's first value's advance for `(l, r)`, if it holds them.
fn pair_advance(p: &PairAdjustment<'_>, l: GlyphId, r: GlyphId) -> Option<i16> {
    match p {
        PairAdjustment::Format1 { coverage, sets } => {
            let i = coverage.get(l)?;
            let (v, _) = sets.get(i)?.get(r)?;
            Some(v.x_advance)
        }
        PairAdjustment::Format2 {
            coverage,
            classes,
            matrix,
        } => {
            coverage.get(l)?;
            let (v, _) = matrix.get((classes.0.get(l), classes.1.get(r)))?;
            Some(v.x_advance)
        }
    }
}

impl Font<'_> {
    /// The kerning between two glyphs in font units (Q2151: pairs only).
    /// The sums saturate: 65,535 values, the most GPOS lookups there are,
    /// fit an `i32`, but a `kern` table may claim more subtables than that.
    pub fn kerning(&self, left: u16, right: u16) -> f64 {
        let (l, r) = (GlyphId(left), GlyphId(right));
        if let Some(gpos) = self
            .face
            .tables()
            .gpos
            .filter(|_| !self.kern_lookups.is_empty())
        {
            let mut sum = 0i32;
            for &li in &self.kern_lookups {
                let Some(lookup) = gpos.lookups.get(li) else {
                    continue;
                };
                for sub in lookup.subtables.into_iter::<PositioningSubtable>() {
                    if let PositioningSubtable::Pair(p) = sub
                        && let Some(v) = pair_advance(&p, l, r)
                    {
                        sum = sum.saturating_add(i32::from(v));
                        break;
                    }
                }
            }
            return f64::from(sum);
        }
        let Some(kern) = self.face.tables().kern else {
            return 0.0;
        };
        let sum: i32 = kern
            .subtables
            .into_iter()
            .filter(|s| s.horizontal && !s.variable && !s.has_cross_stream)
            .filter_map(|s| s.glyphs_kerning(l, r))
            .map(i32::from)
            .fold(0, i32::saturating_add);
        f64::from(sum)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ttf_parser::OutlineBuilder;

    /// #2107: a character table that says it holds more than 4 GiB of
    /// records is read past, not asserted on; the ones before it are read.
    #[test]
    fn a_cmap_with_a_wild_count_is_read_past() {
        let clean = Bundled::InterRegular.bytes();
        let whole = Font::from_bytes(clean).unwrap();
        let cmap = whole.face.raw_face().table(Tag::from_bytes(b"cmap"));
        let cmap = cmap.unwrap().as_ptr() as usize - clean.as_ptr() as usize;
        let long = |at: usize| u32::from_be_bytes(clean[at..at + 4].try_into().unwrap()) as usize;
        // Its second subtable is format 12; the first and third are one.
        let at = cmap + long(cmap + 16);
        assert_eq!(clean[at..at + 2], [0, 12]);
        for (format, count) in [(10, 16), (12, 12), (13, 12), (14, 6)] {
            let mut bytes = clean.to_vec();
            bytes[at + 1] = format;
            bytes[at + count..at + count + 4].fill(0xff);
            let font = Font::from_bytes(&bytes).unwrap();
            assert_eq!(font.cmaps, 1, "format {format}");
            for c in "Hyé\u{10ffff}".chars() {
                assert_eq!(font.glyph(c), whole.glyph(c), "format {format}: {c:?}");
            }
        }
        // The fuzzer's one flipped bit: format 12 read as 14, its count
        // the middle of two other fields.
        let mut bytes = clean.to_vec();
        bytes[at + 1] ^= 2;
        assert_eq!(
            Font::from_bytes(&bytes).unwrap().glyph('y'),
            whole.glyph('y')
        );
        // A sound face is read as `ttf-parser` reads it.
        for b in Bundled::ALL {
            let f = Font::from_bytes(b.bytes()).unwrap();
            for c in ('\0'..='\u{ffff}').chain(['\u{1f600}', '\u{1f12f}']) {
                let theirs = f.face.glyph_index(c).map(|g| g.0).filter(|&g| g != 0);
                assert_eq!(f.glyph(c), theirs, "{c:?}");
            }
        }
    }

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
        assert_eq!(
            Bundled::from_name("inter regular"),
            Some(Bundled::InterRegular)
        );
        assert_eq!(
            Bundled::from_name("Inter SemiBold"),
            Some(Bundled::InterSemiBold)
        );
        assert_eq!(
            Bundled::from_name("inter-4.1-semibold"),
            Some(Bundled::InterSemiBold)
        );
        assert_eq!(Bundled::from_name("Arial Black"), None);
    }

    #[test]
    fn what_is_not_a_single_outline_face_is_refused() {
        assert_eq!(
            Font::from_bytes(b"not a font").err(),
            Some(FontError::Unreadable)
        );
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
        f.face
            .outline_glyph(ttf_parser::GlyphId(g), &mut raw)
            .unwrap();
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
        assert_eq!(
            b.contours[0].len(),
            3,
            "the zero line dropped, the closing line added"
        );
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

    #[test]
    fn runs_join_tangent_curves_and_break_at_corners() {
        let f = inter();
        for c in ['O', 'S', 'B', 'H', '8', 'e', 'g'] {
            let g = f.glyph(c).unwrap();
            for (pieces, runs) in f.pieces(g).iter().zip(f.contours(g)) {
                // The runs hold the same pieces, the same bits, rotated.
                let back: Vec<Piece> = runs.runs.iter().flat_map(Run::pieces).collect();
                assert_eq!(back.len(), pieces.len(), "{c}");
                let k = pieces.iter().position(|p| *p == back[0]).unwrap();
                let rotated: Vec<Piece> = pieces[k..].iter().chain(&pieces[..k]).cloned().collect();
                assert_eq!(back, rotated, "{c}");
                assert!(runs.runs.len() >= 2, "{c}: a loop needs two runs at least");
                for r in &runs.runs {
                    if let Run::Spline {
                        degree,
                        points,
                        knots,
                        mults,
                    } = r
                    {
                        assert_eq!(mults.iter().sum::<usize>() - degree - 1, points.len());
                        assert_eq!(knots.len(), mults.len());
                    }
                }
            }
        }
        // Inter's O is all smooth quadratics: each contour is two runs.
        let o = f.contours(f.glyph('O').unwrap());
        assert!(o.iter().all(|c| c.runs.len() == 2));
        // Its H is all corners: lines only.
        let h = f.contours(f.glyph('H').unwrap());
        assert!(
            h.iter()
                .all(|c| c.runs.iter().all(|r| matches!(r, Run::Line(_))))
        );
    }

    #[test]
    fn a_cusp_is_a_corner() {
        let curve = |a: P, b: P, c: P| Piece::Quad([a, b, c]);
        let into = curve([0.0, 1.0], [0.0, 0.0], [2.0, 0.0]);
        // Straight on is a smooth join; straight back is a cusp.
        let on = curve([2.0, 0.0], [3.0, 0.0], [3.0, 1.0]);
        let back = curve([2.0, 0.0], [1.0, 0.0], [0.0, 1.0]);
        assert!(tangent_join(&into, &on) && continues(&into, &on));
        assert!(!tangent_join(&into, &back) && !continues(&into, &back));
        // So a contour is cut there: `into` and `back` are runs of their own.
        let c = runs(&[into.clone(), back.clone()]);
        assert_eq!(c.runs.len(), 2);
        assert_eq!(
            c.runs.iter().map(Run::pieces).collect::<Vec<_>>(),
            [vec![into], vec![back]]
        );
    }

    #[test]
    fn metrics_are_the_fonts() {
        let f = inter();
        assert_eq!(f.units_per_em(), 2048.0);
        assert_eq!(f.cap_height(), 1490.0, "Inter 4.1's OS/2 sCapHeight");
        assert_eq!(
            f.line_height(),
            1984.0 + 494.0 + f64::from(f.face.line_gap())
        );
        let g = f.glyph('M').unwrap();
        assert_eq!(
            f.advance(g),
            f64::from(f.face.glyph_hor_advance(ttf_parser::GlyphId(g)).unwrap())
        );
    }

    #[test]
    fn pairs_are_kerned_from_gpos() {
        let f = inter();
        let k = |a: char, b: char| f.kerning(f.glyph(a).unwrap(), f.glyph(b).unwrap());
        assert!(k('A', 'V') < 0.0, "AV kerns in: {}", k('A', 'V'));
        assert!(k('T', 'o') < 0.0, "To kerns in: {}", k('T', 'o'));
        assert_eq!(k('H', 'H'), 0.0);
        assert_eq!(k('A', 'V').fract(), 0.0, "whole font units");
        assert!(
            !f.kern_lookups.is_empty(),
            "Inter kerns through GPOS, with no kern table"
        );
    }

    /// A copy of Inter Regular whose `n`th GPOS feature lists no lookups.
    fn without_feature(n: usize) -> Vec<u8> {
        let mut b = Bundled::InterRegular.bytes().to_vec();
        let u16_at = |b: &[u8], i: usize| usize::from(u16::from_be_bytes([b[i], b[i + 1]]));
        let u32_at = |b: &[u8], i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let gpos = (0..u16_at(&b, 4))
            .map(|t| 12 + 16 * t)
            .find(|&r| &b[r..r + 4] == b"GPOS")
            .map(|r| u32_at(&b, r + 8) as usize)
            .unwrap();
        let list = gpos + u16_at(&b, gpos + 6);
        assert!(n < u16_at(&b, list));
        let feature = list + u16_at(&b, list + 2 + 6 * n + 4);
        b[feature + 2..feature + 4].copy_from_slice(&[0, 0]);
        b
    }

    #[test]
    fn one_language_systems_kern_lookups_are_summed() {
        // Inter's GPOS has two kern features: 1 for latn, cyrl and grek,
        // 2 for DFLT, over the same lookups. Each emptied in turn tells
        // which one the layout reads: latn's, not every feature's.
        let k = |f: &Font<'_>| f.kerning(f.glyph('A').unwrap(), f.glyph('V').unwrap());
        let whole = k(&inter());
        let tags = |b: &[u8]| {
            let f = ttf_parser::Face::parse(b, 0).unwrap();
            f.tables()
                .gpos
                .unwrap()
                .features
                .into_iter()
                .map(|f| f.tag)
                .collect::<Vec<_>>()
        };
        let kern = Tag::from_bytes(b"kern");
        assert_eq!(tags(Bundled::InterRegular.bytes())[1], kern);
        assert_eq!(tags(Bundled::InterRegular.bytes())[2], kern);
        let no_latn = without_feature(1);
        assert_eq!(
            k(&Font::from_bytes(&no_latn).unwrap()),
            0.0,
            "latn has no kern lookups"
        );
        let no_dflt = without_feature(2);
        assert_eq!(k(&Font::from_bytes(&no_dflt).unwrap()), whole);
    }
}
